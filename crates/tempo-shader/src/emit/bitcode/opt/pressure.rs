//! Register pressure: how many values a thread holds at once, what a
//! program's profile ([`crate::emit::by_hash::OptProfile`]) makes of the
//! clean-up for it, and the passes that shorten the life of a value
//! ([`super::REGISTERS`]). The card runs fewer warps of a program whose
//! threads hold more registers; the lowering names every dword of every
//! console register, and merging values over blocks ([`super::REUSE`],
//! [`super::FIXED`], [`super::HOIST`]) lengthens their lives.
//!
//! From vodka `crates/larp-shader/src/emit/bitcode/opt.rs` (`OptConfig`,
//! `CseScope`, `LicmMode`, `DescMode`, `SinkRematMode`, `opt_config_for`,
//! `opt_config_of`, `loop_depths`, `compute_liveness_info`,
//! `peak_live_scalars`, `count_invariant_heap_handles`,
//! `sink_and_rematerialize`, `sink_stage_inputs`, `relieve_pressure`,
//! `local_inputs`, `memory_regions`, `raw_srv_key` and their helpers; the profiles adapted there from
//! @frizzynero's nerofrizzy/Whiskey v0.1.1), kept in its shape. Not taken:
//! the measurements by program of `LARP_ADA_FEEDBACK`, the reads with an
//! explicit level in `schedule_read_window` (`material_read`), and
//! `is_promoted_root_srv_load` (a table's buffer view promoted here is read
//! as a constant buffer, which [`Module::is_const_cbuf_load`] takes).

use std::collections::{BTreeMap, HashMap, HashSet};

use super::super::{Bin, Cast, Const, Module, Op, Term, TypeDef, V, for_each_operand};
use super::{Effect, Key, Tree, map_operands, resolve};
use crate::emit::by_hash::OptProfile;

/// How many values a thread holds at once before
/// [`Module::sink_and_rematerialize`] sinks (and
/// [`Module::relieve_pressure`] makes integers again), and before it makes
/// cheap values again: vodka's `SINK_THRESHOLD` and `REMAT_THRESHOLD`.
const PRESSURE_THRESHOLDS: [usize; 2] = [48, 64];

#[cfg(test)]
thread_local! {
    /// [`PRESSURE_THRESHOLDS`] for the tests of this thread, whose programs
    /// are small.
    pub(super) static TEST_THRESHOLDS: std::cell::Cell<[usize; 2]> =
        const { std::cell::Cell::new(PRESSURE_THRESHOLDS) };
}

fn pressure_thresholds() -> [usize; 2] {
    #[cfg(test)]
    return TEST_THRESHOLDS.get();
    #[cfg(not(test))]
    PRESSURE_THRESHOLDS
}

/// Over which blocks [`Module::merge`] gives an instruction the result of
/// an earlier one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CseScope {
    /// Every block above.
    AllCrossBlock,
    /// A read, and a host table read or its dword, only its own block.
    NoFixedCrossBlock,
    /// A read and what [`Module::is_pressure_local_op`] takes, only their
    /// own block.
    LocalPressureOps,
    /// Only its own block.
    AllBlockLocal,
}

/// What [`Module::hoist_loop_invariant`] moves out of a loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LicmMode {
    Full,
    /// From the header alone, 12 a loop at most: divisions, unary calls and
    /// constant reads at computed rows.
    CappedHeader12,
    None,
}

/// What [`Module::place_descriptors`] moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DescMode {
    Full,
    /// Only what is made in a loop.
    LoopOnly,
    /// Only what is made in a loop: 4 heap handles and 2 reads of the
    /// shifts or strides at most (those made in most loop blocks), and no
    /// read of the lists.
    CappedLoop4_2,
    None,
}

/// What [`Module::sink_and_rematerialize`] does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SinkRematMode {
    None,
    CrossBlockAndRemat,
    CrossBlockRematAndIntraBlock,
}

/// How the clean-up runs on one module ([`Module::opt_config_for`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct OptConfig {
    pub(super) cse: CseScope,
    pub(super) dom_loads: bool,
    pub(super) hoist_heap_handles: bool,
    pub(super) licm: LicmMode,
    pub(super) descriptors: DescMode,
    pub(super) sink_remat: SinkRematMode,
    pub(super) wide_shifted_loads: bool,
}

impl Module {
    /// Computes natural loop depth for every block in `self.blocks`.
    pub(super) fn loop_depths(&self, tree: &Tree) -> Vec<u32> {
        let nb = self.blocks.len();
        let mut depth = vec![0u32; nb];
        let mut headers: HashMap<usize, Vec<usize>> = HashMap::new();
        for &h in &tree.order {
            for &p in &tree.preds[h] {
                if Self::dominates(&tree.idom, h, p) {
                    headers.entry(h).or_default().push(p);
                }
            }
        }
        let mut in_loop = vec![false; nb];
        let mut work = Vec::new();
        for (h, tails) in headers {
            in_loop.fill(false);
            in_loop[h] = true;
            work.clear();
            for t in tails {
                if !in_loop[t] {
                    in_loop[t] = true;
                    work.push(t);
                }
            }
            while let Some(b) = work.pop() {
                for &p in &tree.preds[b] {
                    if p < nb && !in_loop[p] {
                        in_loop[p] = true;
                        work.push(p);
                    }
                }
            }
            for b in 0..nb {
                if in_loop[b] {
                    depth[b] += 1;
                }
            }
        }
        depth
    }

    /// Whether the passes of [`super::REGISTERS`] for a pixel program run
    /// on this module (vodka's `LARP_GFX_REG_OPT`).
    pub(super) fn gfx_reg(&self) -> bool {
        self.pixel_stage && self.gfx_reg
    }

    /// A handle of a bound resource: `createHandleFromBinding`, or its
    /// annotation. It names a register of the root signature and holds no
    /// register of the thread.
    pub(super) fn is_bound_handle(&self, id: u32) -> bool {
        let Op::Call(f, args) = &self.insts[id as usize].op else {
            return false;
        };
        match self.funcs[*f as usize].name.as_str() {
            "dx.op.createHandleFromBinding" => true,
            "dx.op.annotateHandle" => args
                .get(1)
                .is_some_and(|&h| self.call_args(h, "dx.op.createHandleFromBinding").is_some()),
            _ => false,
        }
    }

    pub(super) fn is_counted_scalar(&self, id: u32) -> bool {
        let ty = self.insts[id as usize].ty;
        match &self.types[ty.0 as usize] {
            TypeDef::Void => false,
            TypeDef::Struct(Some(name), _) if name == "dx.types.Handle" => {
                !(self.gfx_reg && self.is_bound_handle(id))
            }
            TypeDef::Struct(Some(_), _) => false,
            TypeDef::Struct(None, _) => false,
            _ => true,
        }
    }

    pub(super) fn is_sinkable_pure(&self, effects: &[Effect], id: u32) -> bool {
        if self.class(effects, id) != Effect::Pure {
            return false;
        }
        match &self.insts[id as usize].op {
            Op::Phi(..) | Op::Load(..) | Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) => {
                false
            }
            Op::Extract(V::Inst(src), _) => {
                self.is_host_table_read(*src)
                    || matches!(
                        &self.insts[*src as usize].op,
                        Op::Call(f, _) if self.funcs[*f as usize].name.starts_with("dx.op.cbufferLoadLegacy.")
                    )
            }
            Op::Call(f, args) => {
                let name = self.funcs[*f as usize].name.as_str();
                if name.starts_with("dx.op.loadInput.") {
                    return false;
                }
                if name.starts_with("dx.op.unary.")
                    && args
                        .first()
                        .and_then(|&v| self.int_value(v))
                        .is_some_and(|code| matches!(code, 83..=86))
                {
                    return false;
                }
                true
            }
            _ => true,
        }
    }

    /// Ops that are zero-cost source modifiers, free address offsets, or 1-cycle
    /// ALU/casts: safe to sink/rematerialize into high-pressure loops when their
    /// base operand is already live there.
    pub(super) fn is_remat_zero_or_one_cycle(&self, effects: &[Effect], id: u32) -> bool {
        if !self.is_sinkable_pure(effects, id) {
            return false;
        }
        let inst = &self.insts[id as usize];
        match &inst.op {
            Op::Gep(..) => true,
            Op::Cast(
                Cast::Bitcast
                | Cast::Trunc
                | Cast::ZExt
                | Cast::SExt
                | Cast::FpToUi
                | Cast::FpToSi
                | Cast::UiToFp
                | Cast::SiToFp,
                _,
            ) => self.int_bits(inst.ty) != Some(1),
            Op::Bin(Bin::Sub, a, _)
                if matches!(self.types[inst.ty.0 as usize], TypeDef::Float)
                    && matches!(*a, V::Const(c) if matches!(self.consts[c as usize].1, Const::Float(bits) if f32::from_bits(bits) == 0.0)) =>
            {
                true
            }
            Op::Bin(
                Bin::Add
                | Bin::Sub
                | Bin::Or
                | Bin::And
                | Bin::Xor
                | Bin::Shl
                | Bin::LShr
                | Bin::AShr,
                a,
                b,
            ) if self.int_bits(inst.ty).is_some_and(|bits| bits > 1) => {
                self.int_k(*a).is_some() || self.int_k(*b).is_some()
            }
            Op::Call(f, args) => {
                let name = self.funcs[*f as usize].name.as_str();
                name == "dx.op.binary.i32"
                    && args.len() == 3
                    && args
                        .first()
                        .and_then(|&v| self.int_value(v))
                        .is_some_and(|op| matches!(op, 37..=40))
                    && (self.int_k(args[1]).is_some() || self.int_k(args[2]).is_some())
            }
            _ => false,
        }
    }

    pub(super) fn is_remat_cheap(&self, effects: &[Effect], id: u32) -> bool {
        if self.is_remat_zero_or_one_cycle(effects, id) {
            return true;
        }
        if !self.is_sinkable_pure(effects, id) {
            return false;
        }
        let inst = &self.insts[id as usize];
        match &inst.op {
            Op::Bin(Bin::Add | Bin::Sub | Bin::Mul, ..)
                if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) =>
            {
                true
            }
            Op::Bin(
                Bin::Add
                | Bin::Sub
                | Bin::Or
                | Bin::And
                | Bin::Xor
                | Bin::Shl
                | Bin::LShr
                | Bin::AShr,
                ..,
            ) if self.int_bits(inst.ty).is_some_and(|bits| bits > 1) => true,
            Op::Select(..) if self.int_bits(inst.ty) != Some(1) => true,
            _ => false,
        }
    }

    /// Computes exact cross-block `live_in`, `live_out`, per-block `peak_in_blk`,
    /// and overall peak live scalar/handle count.
    pub(super) fn compute_liveness_info(
        &self,
        tree: &Tree,
    ) -> (Vec<u32>, usize, Vec<u64>, Vec<u64>, Vec<usize>, usize) {
        let nb = self.blocks.len();
        let ni = self.insts.len();
        let mut def_blk = vec![usize::MAX; ni];
        for &b in &tree.order {
            for &id in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                if self.is_counted_scalar(id) {
                    def_blk[id as usize] = b;
                }
            }
        }
        let mut cross_idx = vec![u32::MAX; ni];
        let mut n_cross = 0u32;
        let mut mark_cross = |id: u32| {
            if def_blk[id as usize] != usize::MAX && cross_idx[id as usize] == u32::MAX {
                cross_idx[id as usize] = n_cross;
                n_cross += 1;
            }
        };
        for &b in &tree.order {
            for &p in &self.blocks[b].phis {
                mark_cross(p);
                if let Op::Phi(incoming) = &self.insts[p as usize].op {
                    for &(v, _) in incoming {
                        if let V::Inst(u) = v {
                            mark_cross(u);
                        }
                    }
                }
            }
            for &id in &self.blocks[b].body {
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(u) = v
                        && def_blk[u as usize] != b
                    {
                        mark_cross(u);
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(u), _, _)) = self.blocks[b].term
                && def_blk[u as usize] != b
            {
                mark_cross(u);
            }
        }

        let words = (n_cross as usize).div_ceil(64);
        let mut blk_use = vec![0u64; nb * words];
        let mut blk_def = vec![0u64; nb * words];
        let mut blk_phi_def = vec![0u64; nb * words];
        let mut phi_edges: HashMap<(usize, usize), Vec<u32>> = HashMap::new();
        if words > 0 {
            for &b in &tree.order {
                let base = b * words;
                for &p in &self.blocks[b].phis {
                    let ci = cross_idx[p as usize];
                    if ci != u32::MAX {
                        blk_phi_def[base + (ci as usize) / 64] |= 1u64 << (ci & 63);
                    }
                    if let Op::Phi(incoming) = &self.insts[p as usize].op {
                        for &(v, from) in incoming {
                            if let V::Inst(u) = v {
                                let uci = cross_idx[u as usize];
                                if uci != u32::MAX {
                                    phi_edges.entry((from, b)).or_default().push(uci);
                                }
                            }
                        }
                    }
                }
                for &id in &self.blocks[b].body {
                    for_each_operand(&self.insts[id as usize].op, |v| {
                        if let V::Inst(u) = v {
                            let uci = cross_idx[u as usize];
                            if uci != u32::MAX {
                                let w = (uci as usize) / 64;
                                let bit = 1u64 << (uci & 63);
                                if (blk_def[base + w] | blk_phi_def[base + w]) & bit == 0 {
                                    blk_use[base + w] |= bit;
                                }
                            }
                        }
                    });
                    let ci = cross_idx[id as usize];
                    if ci != u32::MAX {
                        blk_def[base + (ci as usize) / 64] |= 1u64 << (ci & 63);
                    }
                }
                if let Some(Term::CondBr(V::Inst(u), _, _)) = self.blocks[b].term {
                    let uci = cross_idx[u as usize];
                    if uci != u32::MAX {
                        let w = (uci as usize) / 64;
                        let bit = 1u64 << (uci & 63);
                        if (blk_def[base + w] | blk_phi_def[base + w]) & bit == 0 {
                            blk_use[base + w] |= bit;
                        }
                    }
                }
            }
        }

        let mut live_in = vec![0u64; nb * words];
        let mut live_out = vec![0u64; nb * words];
        if words > 0 {
            let mut new_out = vec![0u64; words];
            for _ in 0..16 {
                let mut changed = false;
                for &b in tree.order.iter().rev() {
                    new_out.fill(0);
                    let mut succ_buf = [0usize; 2];
                    let n_succ = match self.blocks[b].term {
                        Some(Term::Br(t)) => {
                            succ_buf[0] = t;
                            1
                        }
                        Some(Term::CondBr(_, t, f)) => {
                            succ_buf[0] = t;
                            succ_buf[1] = f;
                            if t == f { 1 } else { 2 }
                        }
                        _ => 0,
                    };
                    for &s in &succ_buf[..n_succ] {
                        let sb = s * words;
                        for w in 0..words {
                            new_out[w] |= live_in[sb + w] & !blk_phi_def[sb + w];
                        }
                        if let Some(edge_vals) = phi_edges.get(&(b, s)) {
                            for &uci in edge_vals {
                                new_out[(uci as usize) / 64] |= 1u64 << (uci & 63);
                            }
                        }
                    }
                    let bb = b * words;
                    for w in 0..words {
                        let o = new_out[w];
                        let i_val = blk_use[bb + w] | (o & !blk_def[bb + w]) | blk_phi_def[bb + w];
                        if o != live_out[bb + w] || i_val != live_in[bb + w] {
                            live_out[bb + w] = o;
                            live_in[bb + w] = i_val;
                            changed = true;
                        }
                    }
                }
                if !changed {
                    break;
                }
            }
        }

        let effects = self.effects();
        let mut peak = 0usize;
        let mut peak_in_blk = vec![0usize; nb];
        let mut live_cross = vec![0u64; words];
        let mut live_local: HashSet<u32> = HashSet::new();
        for &b in &tree.order {
            let mut cross_cnt = 0usize;
            if words > 0 {
                let bb = b * words;
                for w in 0..words {
                    live_cross[w] = live_out[bb + w];
                    cross_cnt += live_cross[w].count_ones() as usize;
                }
            }
            live_local.clear();
            if let Some(Term::CondBr(V::Inst(u), _, _)) = self.blocks[b].term
                && def_blk[u as usize] != usize::MAX
            {
                let ci = cross_idx[u as usize];
                if ci != u32::MAX {
                    let w = (ci as usize) / 64;
                    let bit = 1u64 << (ci & 63);
                    if live_cross[w] & bit == 0 {
                        live_cross[w] |= bit;
                        cross_cnt += 1;
                    }
                } else {
                    live_local.insert(u);
                }
            }
            let mut b_peak = cross_cnt + live_local.len();
            for &id in self.blocks[b].body.iter().rev() {
                let mut was_live = false;
                if def_blk[id as usize] != usize::MAX {
                    let ci = cross_idx[id as usize];
                    if ci != u32::MAX {
                        let w = (ci as usize) / 64;
                        let bit = 1u64 << (ci & 63);
                        if live_cross[w] & bit != 0 {
                            live_cross[w] &= !bit;
                            cross_cnt -= 1;
                            was_live = true;
                        }
                    } else if live_local.remove(&id) {
                        was_live = true;
                    }
                }
                if !was_live && !self.has_effect(&effects, id) {
                    continue;
                }
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(u) = v
                        && def_blk[u as usize] != usize::MAX
                    {
                        let ci = cross_idx[u as usize];
                        if ci != u32::MAX {
                            let w = (ci as usize) / 64;
                            let bit = 1u64 << (ci & 63);
                            if live_cross[w] & bit == 0 {
                                live_cross[w] |= bit;
                                cross_cnt += 1;
                            }
                        } else {
                            live_local.insert(u);
                        }
                    }
                });
                b_peak = b_peak.max(cross_cnt + live_local.len());
            }
            peak_in_blk[b] = b_peak;
            peak = peak.max(b_peak);
        }
        (cross_idx, words, live_in, live_out, peak_in_blk, peak)
    }

    /// Register-lifetime compression:
    /// 1. Cross-block sinking of pure ops to the LCA of their uses.
    /// 2. Selective rematerialization of cheap ops across high-pressure blocks.
    /// 3. Intra-block sink-to-first-use across large blocks.
    pub(super) fn sink_and_rematerialize(&mut self, mode: SinkRematMode) {
        if mode == SinkRematMode::None || self.blocks.is_empty() {
            return;
        }
        let [sink_threshold, remat_threshold] = pressure_thresholds();
        let tree = self.dominator_tree();
        let (_, _, _, _, _, initial_peak) = self.compute_liveness_info(&tree);
        if initial_peak < sink_threshold {
            return;
        }
        let loop_depth = self.loop_depths(&tree);
        let effects = self.effects();

        // Phase 1: Cross-block zero-cost code sinking (up to 4 passes for chains).
        for _ in 0..4 {
            let (cross_idx, words, live_in, _, peak_in_blk, _) = self.compute_liveness_info(&tree);
            let nb = self.blocks.len();
            let ni = self.insts.len();
            let mut lca = vec![usize::MAX; ni];
            let mut add_use = |v: V, ub: usize| {
                if let V::Inst(u) = v {
                    let cur = lca[u as usize];
                    lca[u as usize] = if cur == usize::MAX {
                        ub
                    } else {
                        tree.common(cur, ub)
                    };
                }
            };
            for &b in &tree.order {
                for &p in &self.blocks[b].phis {
                    if let Op::Phi(incoming) = &self.insts[p as usize].op {
                        for &(v, from) in incoming {
                            add_use(v, from);
                        }
                    }
                }
                for &id in &self.blocks[b].body {
                    for_each_operand(&self.insts[id as usize].op, |v| add_use(v, b));
                }
                if let Some(Term::CondBr(v, _, _)) = self.blocks[b].term {
                    add_use(v, b);
                }
            }

            let mut sunk_to = vec![usize::MAX; ni];
            let mut prefix: Vec<Vec<u32>> = vec![Vec::new(); nb];
            let mut any_sunk = false;
            for &b in &tree.order {
                for &id in &self.blocks[b].body {
                    let dst = lca[id as usize];
                    if dst == usize::MAX
                        || dst == b
                        || !Self::dominates(&tree.idom, b, dst)
                        || !self.is_sinkable_pure(&effects, id)
                    {
                        continue;
                    }
                    let into_deeper_loop = loop_depth[dst] > loop_depth[b];
                    if into_deeper_loop
                        && !(peak_in_blk[dst] >= remat_threshold
                            && self.is_remat_zero_or_one_cycle(&effects, id))
                    {
                        continue;
                    }
                    let mut new_live = 0usize;
                    let mut seen = [u32::MAX; 4];
                    let mut n_seen = 0usize;
                    for_each_operand(&self.insts[id as usize].op, |v| {
                        if let V::Inst(u) = v
                            && self.is_counted_scalar(u)
                            && !seen[..n_seen].contains(&u)
                        {
                            if n_seen < seen.len() {
                                seen[n_seen] = u;
                                n_seen += 1;
                            }
                            let already_live = if words > 0 {
                                let uci = cross_idx[u as usize];
                                uci != u32::MAX
                                    && (live_in[dst * words + (uci as usize) / 64]
                                        & (1u64 << (uci & 63)))
                                        != 0
                            } else {
                                false
                            };
                            if !already_live {
                                new_live += 1;
                            }
                        }
                    });
                    let max_new = if !self.is_counted_scalar(id) || into_deeper_loop {
                        0
                    } else {
                        1
                    };
                    if new_live <= max_new {
                        sunk_to[id as usize] = dst;
                        prefix[dst].push(id);
                        any_sunk = true;
                    }
                }
            }
            if !any_sunk {
                break;
            }
            for &b in &tree.order {
                let mut new_body = std::mem::take(&mut prefix[b]);
                for id in self.blocks[b].body.drain(..) {
                    if sunk_to[id as usize] == usize::MAX {
                        new_body.push(id);
                    }
                }
                self.blocks[b].body = new_body;
            }
        }

        // Phase 2: Selective rematerialization of cheap ops across high-pressure blocks.
        for _ in 0..2 {
            let (cross_idx, words, live_in, _, peak_in_blk, cur_peak) =
                self.compute_liveness_info(&tree);
            if cur_peak < remat_threshold || words == 0 {
                break;
            }
            let ni = self.insts.len();
            let nb = self.blocks.len();
            let mut used_in_phi = vec![false; ni];
            let mut use_blocks: Vec<Vec<usize>> = vec![Vec::new(); ni];
            for &b in &tree.order {
                for &p in &self.blocks[b].phis {
                    if let Op::Phi(incoming) = &self.insts[p as usize].op {
                        for &(v, _) in incoming {
                            if let V::Inst(u) = v {
                                used_in_phi[u as usize] = true;
                            }
                        }
                    }
                }
                for &id in &self.blocks[b].body {
                    for_each_operand(&self.insts[id as usize].op, |v| {
                        if let V::Inst(u) = v {
                            let blks = &mut use_blocks[u as usize];
                            if blks.last() != Some(&b) {
                                blks.push(b);
                            }
                        }
                    });
                }
                if let Some(Term::CondBr(V::Inst(u), _, _)) = self.blocks[b].term {
                    let blks = &mut use_blocks[u as usize];
                    if blks.last() != Some(&b) {
                        blks.push(b);
                    }
                }
            }

            let mut remat_prefix: Vec<Vec<u32>> = vec![Vec::new(); nb];
            let mut per_blk_repl: HashMap<(usize, u32), V> = HashMap::new();
            for &b in &tree.order {
                for &id in &self.blocks[b].body {
                    if used_in_phi[id as usize] || !self.is_remat_cheap(&effects, id) {
                        continue;
                    }
                    let uci = cross_idx[id as usize];
                    if uci == u32::MAX {
                        continue;
                    }
                    let is_tiny = self.is_remat_zero_or_one_cycle(&effects, id);
                    let max_clones = if is_tiny { 48 } else { 12 };
                    let ubs = &use_blocks[id as usize];
                    let other_ubs: Vec<usize> = ubs.iter().copied().filter(|&ub| ub != b).collect();
                    if other_ubs.is_empty() || other_ubs.len() > max_clones {
                        continue;
                    }
                    let uw = (uci as usize) / 64;
                    let ubit = 1u64 << (uci & 63);
                    let hits_high = tree.order.iter().any(|&x| {
                        peak_in_blk[x] >= remat_threshold && (live_in[x * words + uw] & ubit) != 0
                    });
                    if !hits_high {
                        continue;
                    }
                    let ok = other_ubs.iter().all(|&ub| {
                        if loop_depth[ub] > loop_depth[b]
                            && !(is_tiny && peak_in_blk[ub] >= remat_threshold)
                        {
                            return false;
                        }
                        let mut ops_live = true;
                        for_each_operand(&self.insts[id as usize].op, |v| {
                            if let V::Inst(op) = v
                                && self.is_counted_scalar(op)
                            {
                                let oci = cross_idx[op as usize];
                                if oci == u32::MAX
                                    || (live_in[ub * words + (oci as usize) / 64]
                                        & (1u64 << (oci & 63)))
                                        == 0
                                {
                                    ops_live = false;
                                }
                            }
                        });
                        ops_live
                    });
                    if !ok {
                        continue;
                    }
                    let template = self.insts[id as usize].clone();
                    for ub in other_ubs {
                        let clone_id = self.insts.len() as u32;
                        self.insts.push(template.clone());
                        remat_prefix[ub].push(clone_id);
                        per_blk_repl.insert((ub, id), V::Inst(clone_id));
                    }
                }
            }
            if per_blk_repl.is_empty() {
                break;
            }
            for &b in &tree.order {
                let mut pref = std::mem::take(&mut remat_prefix[b]);
                if !pref.is_empty() {
                    for &cid in &pref {
                        map_operands(&mut self.insts[cid as usize].op, |v| {
                            if let V::Inst(u) = v
                                && let Some(&r) = per_blk_repl.get(&(b, u))
                            {
                                r
                            } else {
                                v
                            }
                        });
                    }
                    for &id in &self.blocks[b].body {
                        map_operands(&mut self.insts[id as usize].op, |v| {
                            if let V::Inst(u) = v
                                && let Some(&r) = per_blk_repl.get(&(b, u))
                            {
                                r
                            } else {
                                v
                            }
                        });
                    }
                    if let Some(Term::CondBr(V::Inst(u), t, f)) = self.blocks[b].term
                        && let Some(&r) = per_blk_repl.get(&(b, u))
                    {
                        self.blocks[b].term = Some(Term::CondBr(r, t, f));
                    }
                    pref.append(&mut self.blocks[b].body);
                    self.blocks[b].body = pref;
                }
            }
        }

        // Phase 3: Zero-cost intra-block sink-to-first-use across large blocks.
        if mode != SinkRematMode::CrossBlockRematAndIntraBlock {
            return;
        }
        let (cross_idx, words, _, live_out, _, _) = self.compute_liveness_info(&tree);
        let effects = self.effects();
        for &b in &tree.order {
            if self.blocks[b].body.len() < 12 {
                continue;
            }
            let mut body = std::mem::take(&mut self.blocks[b].body);
            let term_use = match self.blocks[b].term {
                Some(Term::CondBr(V::Inst(u), _, _)) => Some(u),
                _ => None,
            };
            let mut idx = body.len();
            while idx > 0 {
                idx -= 1;
                let id = body[idx];
                if !self.is_sinkable_pure(&effects, id) {
                    continue;
                }
                let mut first_use = None;
                for (pos, &other) in body.iter().enumerate().skip(idx + 1) {
                    let mut uses_id = false;
                    for_each_operand(&self.insts[other as usize].op, |v| {
                        if v == V::Inst(id) {
                            uses_id = true;
                        }
                    });
                    if uses_id {
                        first_use = Some(pos);
                        break;
                    }
                }
                let target = match first_use {
                    Some(pos) => pos,
                    None => {
                        let used_after = term_use == Some(id)
                            || (words > 0
                                && cross_idx[id as usize] != u32::MAX
                                && (live_out[b * words + (cross_idx[id as usize] as usize) / 64]
                                    & (1u64 << (cross_idx[id as usize] & 63)))
                                    != 0);
                        if used_after {
                            body.len()
                        } else {
                            continue;
                        }
                    }
                };
                if target <= idx + 1 {
                    continue;
                }
                let mut killed = 0usize;
                let mut seen = [u32::MAX; 4];
                let mut n_seen = 0usize;
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(u) = v
                        && self.is_counted_scalar(u)
                        && !seen[..n_seen].contains(&u)
                    {
                        if n_seen < seen.len() {
                            seen[n_seen] = u;
                            n_seen += 1;
                        }
                        let live_later = term_use == Some(u)
                            || (words > 0
                                && (u as usize) < cross_idx.len()
                                && cross_idx[u as usize] != u32::MAX
                                && (live_out[b * words + (cross_idx[u as usize] as usize) / 64]
                                    & (1u64 << (cross_idx[u as usize] & 63)))
                                    != 0)
                            || body[idx + 1..].iter().any(|&other| {
                                let mut found = false;
                                for_each_operand(&self.insts[other as usize].op, |ov| {
                                    if ov == V::Inst(u) {
                                        found = true;
                                    }
                                });
                                found
                            });
                        if !live_later {
                            killed += 1;
                        }
                    }
                });
                let max_killed = if self.is_counted_scalar(id) { 1 } else { 0 };
                if killed <= max_killed {
                    let moved = body.remove(idx);
                    body.insert(target - 1, moved);
                }
            }
            self.blocks[b].body = body;
        }
    }

    /// Estimates exact CFG peak simultaneously live scalar/handle SSA values.
    pub(super) fn peak_live_scalars(&self) -> usize {
        if self.blocks.is_empty() {
            return 0;
        }
        let tree = self.dominator_tree();
        self.compute_liveness_info(&tree).5
    }

    /// Counts distinct descriptor-invariant `createHandleFromHeap` expressions
    /// that `place_descriptors()` would hoist into dominators/preheaders.
    pub(super) fn count_invariant_heap_handles(&self) -> usize {
        if self.blocks.is_empty() {
            return 0;
        }
        let tree = self.dominator_tree();
        let mut keys: HashMap<Key, usize> = HashMap::new();
        let mut values: Vec<u32> = Vec::new();
        let mut numbers = vec![None::<usize>; self.insts.len()];
        let mut heap_handles = 0usize;
        for &b in &tree.order {
            for &i in &self.blocks[b].body {
                let Some((_, unused)) = self.descriptor_op(i) else {
                    continue;
                };
                let mut canonical = self.insts[i as usize].clone();
                let mut invariant = true;
                map_operands(&mut canonical.op, |v| match v {
                    V::Const(_) if !self.undef_value(v) || Some(v) == unused => v,
                    V::Inst(j) if numbers[j as usize].is_some() => {
                        V::Inst(values[numbers[j as usize].unwrap()])
                    }
                    _ => {
                        invariant = false;
                        v
                    }
                });
                if !invariant {
                    continue;
                }
                let Some(key) = self.key_of(&canonical) else {
                    continue;
                };
                let n = *keys.entry(key).or_insert_with(|| {
                    let n = values.len();
                    values.push(i);
                    if let Op::Call(f, _) = self.insts[i as usize].op
                        && self.funcs[f as usize].name == "dx.op.createHandleFromHeap"
                    {
                        heap_handles += 1;
                    }
                    n
                });
                numbers[i as usize] = Some(n);
            }
        }
        heap_handles
    }

    pub(super) fn is_host_table_or_extract(&self, i: u32) -> bool {
        match &self.insts[i as usize].op {
            Op::Call(..) => self.is_host_table_read(i),
            Op::Extract(V::Inst(src), _) => self.is_host_table_read(*src),
            _ => false,
        }
    }

    /// True when `i` is a `dx.op.cbufferLoadLegacy.*` with a compile-time constant row index.
    pub(super) fn is_const_cbuf_load(&self, i: u32) -> bool {
        let Op::Call(f, args) = &self.insts[i as usize].op else {
            return false;
        };
        self.funcs[*f as usize]
            .name
            .starts_with("dx.op.cbufferLoadLegacy.")
            && args.get(2).is_some_and(|&idx| self.int_k(idx).is_some())
    }

    pub(super) fn is_pressure_local_op(&self, i: u32) -> bool {
        match &self.insts[i as usize].op {
            Op::Call(f, args) => {
                let name = self.funcs[*f as usize].name.as_str();
                if name == "dx.op.createHandleFromHeap" {
                    return true;
                }
                if name == "dx.op.annotateHandle" {
                    return args.get(1).is_some_and(|&h| {
                        self.call_args(h, "dx.op.createHandleFromHeap").is_some()
                    });
                }
                self.is_host_table_read(i) || self.is_const_cbuf_load(i)
            }
            Op::Extract(V::Inst(src), _) => {
                self.is_host_table_read(*src) || self.is_const_cbuf_load(*src)
            }
            Op::Bin(
                Bin::Add
                | Bin::Sub
                | Bin::Or
                | Bin::And
                | Bin::Xor
                | Bin::Shl
                | Bin::LShr
                | Bin::AShr,
                a,
                b,
            ) => self.int_k(*a).is_some() || self.int_k(*b).is_some(),
            _ => false,
        }
    }

    /// What `profile` runs on this module: `Auto` by how many values its
    /// threads hold at once and how many heap handles the draw makes
    /// (`Balanced`, `WideLoads` or `Standard`); a pixel program `Auto`
    /// finds `Balanced` also sinks and makes again ([`super::REGISTERS`]).
    pub(super) fn opt_config_for(&self, passes: u32, profile: OptProfile) -> OptConfig {
        let resolved = match profile {
            OptProfile::Auto => {
                const HIGH_PRESSURE_LIVE: usize = 64;
                const HIGH_PRESSURE_INV_HANDLES: usize = 10;
                const VERY_HIGH_PRESSURE_LIVE: usize = 84;
                const LOW_PRESSURE_WIDE_MAX: usize = 56;
                if passes & super::DEAD != 0 && !self.blocks.is_empty() {
                    let peak = self.peak_live_scalars();
                    super::PRESSURE_SEEN.with(|c| c.set([0, peak as u32, 0]));
                    let inv = self.count_invariant_heap_handles();
                    if peak >= VERY_HIGH_PRESSURE_LIVE
                        || (peak >= HIGH_PRESSURE_LIVE && inv >= HIGH_PRESSURE_INV_HANDLES)
                    {
                        OptProfile::Balanced
                    } else if peak < LOW_PRESSURE_WIDE_MAX {
                        OptProfile::WideLoads
                    } else {
                        OptProfile::Standard
                    }
                } else {
                    OptProfile::Standard
                }
            }
            other => other,
        };
        super::PRESSURE_SEEN.with(|c| {
            let ran = match (profile, resolved) {
                (OptProfile::Auto, OptProfile::WideLoads) => 2,
                (OptProfile::Auto, OptProfile::Balanced) => 3,
                (OptProfile::Auto, _) => 1,
                _ => 4,
            };
            let [_, before, after] = c.get();
            c.set([ran, before, after]);
        });
        if profile == OptProfile::Auto && resolved == OptProfile::Balanced && self.gfx_reg() {
            return OptConfig {
                sink_remat: SinkRematMode::CrossBlockAndRemat,
                ..self.opt_config_of(resolved)
            };
        }
        self.opt_config_of(resolved)
    }

    /// What profile `resolved` runs (`Auto`: as `Standard`).
    pub(super) fn opt_config_of(&self, resolved: OptProfile) -> OptConfig {
        match resolved {
            OptProfile::Auto | OptProfile::Standard => OptConfig {
                cse: CseScope::AllCrossBlock,
                dom_loads: true,
                hoist_heap_handles: true,
                licm: LicmMode::Full,
                descriptors: DescMode::Full,
                sink_remat: SinkRematMode::None,
                wide_shifted_loads: false,
            },
            OptProfile::WideLoads => OptConfig {
                cse: CseScope::AllCrossBlock,
                dom_loads: true,
                hoist_heap_handles: true,
                licm: LicmMode::Full,
                descriptors: DescMode::Full,
                sink_remat: SinkRematMode::None,
                wide_shifted_loads: true,
            },
            OptProfile::Balanced => OptConfig {
                cse: CseScope::LocalPressureOps,
                dom_loads: false,
                hoist_heap_handles: false,
                licm: LicmMode::CappedHeader12,
                descriptors: DescMode::CappedLoop4_2,
                sink_remat: SinkRematMode::None,
                wide_shifted_loads: false,
            },
            OptProfile::Aggressive => OptConfig {
                cse: CseScope::AllBlockLocal,
                dom_loads: false,
                hoist_heap_handles: false,
                licm: LicmMode::None,
                descriptors: DescMode::None,
                sink_remat: SinkRematMode::None,
                wide_shifted_loads: false,
            },
            OptProfile::NoFixed => OptConfig {
                cse: CseScope::NoFixedCrossBlock,
                dom_loads: false,
                hoist_heap_handles: false,
                licm: LicmMode::Full,
                descriptors: DescMode::None,
                sink_remat: SinkRematMode::None,
                wide_shifted_loads: false,
            },
            OptProfile::NoHoist => OptConfig {
                cse: CseScope::AllCrossBlock,
                dom_loads: true,
                hoist_heap_handles: false,
                licm: LicmMode::None,
                descriptors: DescMode::None,
                sink_remat: SinkRematMode::None,
                wide_shifted_loads: false,
            },
            OptProfile::RematOnly => OptConfig {
                cse: CseScope::AllCrossBlock,
                dom_loads: true,
                hoist_heap_handles: true,
                licm: LicmMode::Full,
                descriptors: DescMode::Full,
                sink_remat: SinkRematMode::CrossBlockAndRemat,
                wide_shifted_loads: false,
            },
            OptProfile::BalancedRemat => OptConfig {
                cse: CseScope::LocalPressureOps,
                dom_loads: false,
                hoist_heap_handles: false,
                licm: LicmMode::CappedHeader12,
                descriptors: DescMode::CappedLoop4_2,
                sink_remat: SinkRematMode::CrossBlockAndRemat,
                wide_shifted_loads: false,
            },
            OptProfile::BalancedSinkRemat => OptConfig {
                cse: CseScope::LocalPressureOps,
                dom_loads: false,
                hoist_heap_handles: false,
                licm: LicmMode::CappedHeader12,
                descriptors: DescMode::CappedLoop4_2,
                sink_remat: SinkRematMode::CrossBlockRematAndIntraBlock,
                wide_shifted_loads: false,
            },
            OptProfile::AggressiveRemat => OptConfig {
                cse: CseScope::AllBlockLocal,
                dom_loads: false,
                hoist_heap_handles: false,
                licm: LicmMode::None,
                descriptors: DescMode::None,
                sink_remat: SinkRematMode::CrossBlockAndRemat,
                wide_shifted_loads: false,
            },
            OptProfile::AggressiveSinkRemat => OptConfig {
                cse: CseScope::AllBlockLocal,
                dom_loads: false,
                hoist_heap_handles: false,
                licm: LicmMode::None,
                descriptors: DescMode::None,
                sink_remat: SinkRematMode::CrossBlockRematAndIntraBlock,
                wide_shifted_loads: false,
            },
            OptProfile::NoHoistRemat => OptConfig {
                cse: CseScope::AllCrossBlock,
                dom_loads: true,
                hoist_heap_handles: false,
                licm: LicmMode::None,
                descriptors: DescMode::None,
                sink_remat: SinkRematMode::CrossBlockAndRemat,
                wide_shifted_loads: false,
            },
            OptProfile::NoFixedRemat => OptConfig {
                cse: CseScope::NoFixedCrossBlock,
                dom_loads: false,
                hoist_heap_handles: false,
                licm: LicmMode::Full,
                descriptors: DescMode::None,
                sink_remat: SinkRematMode::CrossBlockAndRemat,
                wide_shifted_loads: false,
            },
            OptProfile::BalancedWide => OptConfig {
                cse: CseScope::LocalPressureOps,
                dom_loads: false,
                hoist_heap_handles: false,
                licm: LicmMode::CappedHeader12,
                descriptors: DescMode::CappedLoop4_2,
                sink_remat: SinkRematMode::None,
                wide_shifted_loads: true,
            },
            OptProfile::BalancedRematWide => OptConfig {
                cse: CseScope::LocalPressureOps,
                dom_loads: false,
                hoist_heap_handles: false,
                licm: LicmMode::CappedHeader12,
                descriptors: DescMode::CappedLoop4_2,
                sink_remat: SinkRematMode::CrossBlockAndRemat,
                wide_shifted_loads: true,
            },
            OptProfile::BalancedSinkRematWide => OptConfig {
                cse: CseScope::LocalPressureOps,
                dom_loads: false,
                hoist_heap_handles: false,
                licm: LicmMode::CappedHeader12,
                descriptors: DescMode::CappedLoop4_2,
                sink_remat: SinkRematMode::CrossBlockRematAndIntraBlock,
                wide_shifted_loads: true,
            },
            OptProfile::NoHoistWide => OptConfig {
                cse: CseScope::AllCrossBlock,
                dom_loads: true,
                hoist_heap_handles: false,
                licm: LicmMode::None,
                descriptors: DescMode::None,
                sink_remat: SinkRematMode::None,
                wide_shifted_loads: true,
            },
            OptProfile::AggressiveSinkRematWide => OptConfig {
                cse: CseScope::AllBlockLocal,
                dom_loads: false,
                hoist_heap_handles: false,
                licm: LicmMode::None,
                descriptors: DescMode::None,
                sink_remat: SinkRematMode::CrossBlockRematAndIntraBlock,
                wide_shifted_loads: true,
            },
            OptProfile::LoopOnlyDesc => OptConfig {
                cse: CseScope::AllCrossBlock,
                dom_loads: true,
                hoist_heap_handles: false,
                licm: LicmMode::Full,
                descriptors: DescMode::LoopOnly,
                sink_remat: SinkRematMode::None,
                wide_shifted_loads: false,
            },
            OptProfile::LoopOnlyDescWide => OptConfig {
                cse: CseScope::AllCrossBlock,
                dom_loads: true,
                hoist_heap_handles: false,
                licm: LicmMode::Full,
                descriptors: DescMode::LoopOnly,
                sink_remat: SinkRematMode::None,
                wide_shifted_loads: true,
            },
        }
    }

    /// Operations whose output depends only on the operands of this lane.
    /// Memory, handles and operations that observe other lanes end the walk.
    pub(super) fn propagates_demand(&self, op: &Op) -> bool {
        match op {
            Op::Bin(..) | Op::Cast(..) | Op::Cmp(..) | Op::Extract(..) => true,
            Op::Call(f, args) => {
                let Some(name) = self.funcs[*f as usize].name.strip_prefix("dx.op.") else {
                    return false;
                };
                match name.split('.').next().unwrap() {
                    "unary" => args
                        .first()
                        .and_then(|&v| self.int_value(v))
                        .is_some_and(|code| matches!(code, 6..=29)),
                    "binary" | "tertiary" | "unaryBits" | "dot2" | "dot3" | "dot4"
                    | "isSpecialFloat" | "legacyF16ToF32" | "legacyF32ToF16" => true,
                    _ => false,
                }
            }
            _ => false,
        }
    }

    pub(super) fn lane_local_use(&self, i: u32) -> bool {
        let op = &self.insts[i as usize].op;
        match op {
            Op::Bin(..) | Op::Cast(..) | Op::Cmp(..) | Op::Select(..) | Op::Extract(..) => true,
            Op::Call(f, _) => {
                self.propagates_demand(op)
                    || self.funcs[*f as usize]
                        .name
                        .starts_with("dx.op.storeOutput.")
            }
            _ => false,
        }
    }

    pub(super) fn sink_stage_inputs(&mut self) -> bool {
        if self.blocks.len() < 2 {
            return false;
        }
        let is_input: Vec<bool> = self
            .funcs
            .iter()
            .map(|f| f.name.starts_with("dx.op.loadInput."))
            .collect();
        if !is_input.iter().any(|&r| r) {
            return false;
        }
        let tree = self.dominator_tree();
        let loop_depth = self.loop_depths(&tree);
        let reached = |b: usize| b == 0 || tree.idom.get(b).is_some_and(|&d| d != usize::MAX);
        let mut changed = false;
        for round in 0..2 {
            let ni = self.insts.len();
            let input_call = |m: &Self, v: V| matches!(m.op_of(v), Some(Op::Call(f, _)) if is_input[*f as usize]);
            let movable = |m: &Self, id: u32| match &m.insts[id as usize].op {
                Op::Call(f, _) => round == 1 && is_input[*f as usize],
                &Op::Cast(Cast::Bitcast | Cast::ZExt, src) => round == 0 && input_call(m, src),
                _ => false,
            };
            let mut lca = vec![usize::MAX; ni];
            let mut pinned = vec![false; ni];
            let add_use = |lca: &mut [usize], v: V, at: usize| {
                if let V::Inst(u) = v {
                    let cur = lca[u as usize];
                    lca[u as usize] = if cur == usize::MAX {
                        at
                    } else {
                        tree.common(cur, at)
                    };
                }
            };
            for &b in &tree.order {
                for &p in &self.blocks[b].phis {
                    if let Op::Phi(incoming) = &self.insts[p as usize].op {
                        for &(v, from) in incoming {
                            if reached(from) {
                                add_use(&mut lca, v, from);
                            } else if let V::Inst(u) = v {
                                pinned[u as usize] = true;
                            }
                        }
                    }
                }
                for &id in &self.blocks[b].body {
                    let local = self.lane_local_use(id);
                    for_each_operand(&self.insts[id as usize].op, |v| {
                        add_use(&mut lca, v, b);
                        if !local && let V::Inst(u) = v {
                            pinned[u as usize] = true;
                        }
                    });
                }
                if let Some(Term::CondBr(v, _, _)) = self.blocks[b].term {
                    add_use(&mut lca, v, b);
                }
            }
            for (b, blk) in self.blocks.iter().enumerate() {
                if reached(b) {
                    continue;
                }
                for &id in blk.phis.iter().chain(&blk.body) {
                    for_each_operand(&self.insts[id as usize].op, |v| {
                        if let V::Inst(u) = v {
                            pinned[u as usize] = true;
                        }
                    });
                }
                if let Some(Term::CondBr(V::Inst(u), _, _)) = blk.term {
                    pinned[u as usize] = true;
                }
            }
            let mut moved = vec![false; ni];
            let mut prefix: Vec<Vec<u32>> = vec![Vec::new(); self.blocks.len()];
            for &b in &tree.order {
                for &id in &self.blocks[b].body {
                    if pinned[id as usize] || lca[id as usize] == usize::MAX || !movable(self, id) {
                        continue;
                    }
                    let mut dst = lca[id as usize];
                    while dst != b && loop_depth[dst] > loop_depth[b] {
                        dst = tree.idom[dst];
                    }
                    if dst == b || !Self::dominates(&tree.idom, b, dst) {
                        continue;
                    }
                    moved[id as usize] = true;
                    prefix[dst].push(id);
                    changed = true;
                }
            }
            if !changed {
                continue;
            }
            for &b in &tree.order {
                let mut body = std::mem::take(&mut prefix[b]);
                for id in self.blocks[b].body.drain(..) {
                    if !moved[id as usize] {
                        body.push(id);
                    }
                }
                self.blocks[b].body = body;
            }
        }
        changed
    }

    pub(super) fn memory_regions(&self, tree: &Tree, effects: &[Effect]) -> Vec<usize> {
        let n = self.blocks.len();
        let mut entry: Vec<_> = (0..n).collect();
        let mut exit = vec![None; n];
        for &b in &tree.order {
            if let Some((&p, rest)) = tree.preds[b].split_first()
                && let Some(region) = exit[p]
                && rest.iter().all(|&p| exit[p] == Some(region))
            {
                entry[b] = region;
            }
            exit[b] = Some(
                self.blocks[b]
                    .body
                    .iter()
                    .rev()
                    .find(|&&i| self.class(effects, i) == Effect::Writes)
                    .map_or(entry[b], |&i| n + i as usize),
            );
        }
        entry
    }

    pub(super) fn raw_srv_key(&self, i: u32, region: usize) -> Option<Key> {
        let (f, args, _) = self.raw_srv_load(i)?;
        // Handle, offset, mask and alignment must all match the dominating load.
        Some(Key::BufferRead(region, f, args.to_vec()))
    }

    pub(super) fn schedule_room(peak: usize) -> bool {
        [40, 48, 64, 80]
            .into_iter()
            .find(|&limit| limit >= peak)
            .is_some_and(|limit| peak + 5 <= limit)
    }

    pub(super) fn cheap_integer(&self, id: u32) -> bool {
        let inst = &self.insts[id as usize];
        match inst.op {
            Op::Bin(
                Bin::Add
                | Bin::Sub
                | Bin::Or
                | Bin::And
                | Bin::Xor
                | Bin::Shl
                | Bin::LShr
                | Bin::AShr,
                ..,
            ) => self.int_bits(inst.ty) == Some(32),
            Op::Cmp(_, a, _) => self.int_bits(self.type_of(a)) == Some(32),
            _ => false,
        }
    }

    /// In a block of 12 instructions or more: where it holds 48 values at
    /// once or more, a cheap integer read for the last time long after its
    /// read before is made again there ([`Self::split_integer_lifetime`]);
    /// where it has room below the next step of the card's register
    /// counts, a read of a buffer or texel starts before the arithmetic
    /// just above it that it does not wait for
    /// ([`Self::schedule_read_window`]). Vodka's `relieve_pressure` as it
    /// runs without a measurement of the program (`LARP_ADA_FEEDBACK`,
    /// which is not taken).
    pub(super) fn relieve_pressure(&mut self) {
        let tree = self.dominator_tree();
        let (_, _, _, _, peaks, _) = self.compute_liveness_info(&tree);
        for &b in &tree.order {
            if self.blocks[b].body.len() < 12 {
                continue;
            }
            if peaks[b] >= pressure_thresholds()[0] {
                self.remat_last_use(b);
            }
            if Self::schedule_room(peaks[b]) {
                self.schedule_reads(b);
            }
        }
    }

    pub(super) fn remat_last_use(&mut self, b: usize) {
        self.split_integer_lifetime(b, 24);
    }

    pub(super) fn split_integer_lifetime(&mut self, b: usize, min_gap: usize) {
        let body = std::mem::take(&mut self.blocks[b].body);
        let mut last = HashMap::new();
        let mut pinned = HashSet::new();
        let mut out = Vec::with_capacity(body.len());
        for (pos, &id) in body.iter().enumerate() {
            for_each_operand(&self.insts[id as usize].op, |v| {
                last.insert(v, pos);
            });
        }
        let mut previous = HashMap::new();
        for (pos, id) in body.into_iter().enumerate() {
            let mut operands = Vec::new();
            for_each_operand(&self.insts[id as usize].op, |v| {
                if let V::Inst(_) = v {
                    operands.push(v);
                }
            });
            for v in operands {
                let V::Inst(src) = v else { continue };
                let Some(prev) = previous.insert(v, pos) else {
                    continue;
                };
                if pos - prev < min_gap
                    || last[&v] != pos
                    || pinned.contains(&v)
                    || !self.cheap_integer(src)
                {
                    continue;
                }
                let mut live = true;
                for_each_operand(&self.insts[src as usize].op, |input| {
                    if matches!(input, V::Inst(_)) {
                        live &= last.get(&input).is_some_and(|&end| end > pos);
                        pinned.insert(input);
                    }
                });
                if !live {
                    continue;
                }
                let copy = self.insts.len() as u32;
                self.insts.push(self.insts[src as usize].clone());
                out.push(copy);
                map_operands(&mut self.insts[id as usize].op, |x| {
                    if x == v { V::Inst(copy) } else { x }
                });
            }
            out.push(id);
        }
        self.blocks[b].body = out;
    }

    pub(super) fn schedule_reads(&mut self, b: usize) {
        self.schedule_read_window(b, 12);
    }

    pub(super) fn schedule_read_window(&mut self, b: usize, window: usize) {
        let mut body = std::mem::take(&mut self.blocks[b].body);
        let mut floor = 0;
        for end in 1..body.len() {
            let id = body[end];
            let Op::Call(f, args) = &self.insts[id as usize].op else {
                continue;
            };
            let name = &self.funcs[*f as usize].name;
            if self.raw_srv_load(id).is_none() && !name.starts_with("dx.op.textureLoad.") {
                continue;
            }
            let mut begin = end;
            while begin > floor.max(end.saturating_sub(window)) {
                let prior = body[begin - 1];
                if args.contains(&V::Inst(prior))
                    || !matches!(
                        self.insts[prior as usize].op,
                        Op::Bin(..) | Op::Cast(..) | Op::Cmp(..) | Op::Select(..)
                    )
                {
                    break;
                }
                begin -= 1;
            }
            body[begin..=end].rotate_right(1);
            floor = end + 1;
        }
        self.blocks[b].body = body;
    }

    pub(super) fn delay_input_casts(&mut self) {
        let effects = self.effects();
        for b in 0..self.blocks.len() {
            let body = &self.blocks[b].body;
            if body.len() < 12 {
                continue;
            }
            let mut reads = HashMap::new();
            for &id in body {
                if let Op::Call(f, args) = &self.insts[id as usize].op
                    && self.funcs[*f as usize].name.starts_with("dx.op.loadInput.")
                    && args.iter().all(|v| matches!(v, V::Const(_)))
                {
                    reads.insert(id, 0usize);
                }
            }
            if reads.is_empty() {
                continue;
            }
            let mut casts: HashMap<u32, (u32, usize, usize)> = HashMap::new();
            let mut pending = HashMap::new();
            let mut epoch = 0usize;
            for (at, &id) in body.iter().enumerate() {
                let op = &self.insts[id as usize].op;
                for_each_operand(op, |v| {
                    let V::Inst(src) = v else { return };
                    if let Some(count) = reads.get_mut(&src) {
                        *count += 1;
                    }
                    if let Some((input, start, segment)) = casts.remove(&src)
                        && epoch == segment
                        && at >= start + 8
                        && self.lane_local_use(id)
                    {
                        pending.insert(src, (input, id));
                    }
                });
                if let Op::Cast(Cast::Bitcast | Cast::ZExt, V::Inst(input)) = *op
                    && reads.contains_key(&input)
                {
                    casts.insert(id, (input, at, epoch));
                }
                if matches!(self.class(&effects, id), Effect::Writes | Effect::Lanes) {
                    epoch += 1;
                }
            }
            pending.retain(|_, (input, _)| reads[&*input] == 1);
            if pending.is_empty() {
                continue;
            }
            let mut before: HashMap<u32, Vec<u32>> = HashMap::new();
            let mut out = Vec::with_capacity(body.len());
            for &id in body {
                if let Some((_, first)) = pending.get(&id) {
                    before.entry(*first).or_default().push(id);
                } else {
                    if let Some(ids) = before.remove(&id) {
                        out.extend(ids);
                    }
                    out.push(id);
                }
            }
            self.blocks[b].body = out;
        }
    }

    /// Within each block, an input read at constant places is read once,
    /// just before its first use (after [`Self::delay_input_casts`]: a cast
    /// of an input read once, first used 8 instructions or more after it
    /// with no write or lane operation between, moves to that use).
    pub(super) fn local_inputs(&mut self) {
        if !self
            .funcs
            .iter()
            .any(|f| f.name.starts_with("dx.op.loadInput."))
        {
            return;
        }
        self.delay_input_casts();
        let mut repl = vec![None; self.insts.len()];
        for block in &mut self.blocks {
            let mut seen = HashMap::new();
            let mut pending = BTreeMap::new();
            let mut out = Vec::with_capacity(block.body.len());
            for id in std::mem::take(&mut block.body) {
                let op = &self.insts[id as usize].op;
                if let Op::Call(f, args) = op
                    && self.funcs[*f as usize].name.starts_with("dx.op.loadInput.")
                    && args.iter().all(|arg| matches!(arg, V::Const(_)))
                {
                    let first = *seen.entry((*f, args.clone())).or_insert(id);
                    if first != id {
                        repl[id as usize] = Some(V::Inst(first));
                    } else {
                        pending.insert(id, ());
                    }
                    continue;
                }
                for_each_operand(op, |arg| {
                    if let V::Inst(src) = resolve(&repl, arg)
                        && pending.remove(&src).is_some()
                    {
                        out.push(src);
                    }
                });
                out.push(id);
            }
            out.extend(pending.into_keys());
            block.body = out;
        }
        self.rewrite_values(&repl);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Kit, kit};
    use super::super::*;
    use crate::emit::bitcode::pred;

    /// The operands of each store left in block `b`.
    fn stores(m: &Module, b: usize) -> Vec<Vec<V>> {
        m.blocks[b]
            .body
            .iter()
            .filter_map(|&i| match &m.insts[i as usize].op {
                Op::Call(g, args) if m.funcs[*g as usize].name.contains("Store") => {
                    Some(args.clone())
                }
                _ => None,
            })
            .collect()
    }

    /// entry: `c = x < y`, branch to `then` or `other`, which join.
    struct Diamond {
        k: Kit,
        x: V,
        y: V,
        c: V,
        then: usize,
        other: usize,
        join: usize,
    }

    fn diamond() -> Diamond {
        let mut k = kit();
        let (one, two) = (k.m.i32(1), k.m.i32(2));
        let x = k.m.call(k.b, k.reads, vec![one, one]);
        let y = k.m.call(k.b, k.reads, vec![two, two]);
        let c = k.m.cmp(k.b, pred::IULT, x, y);
        let (then, other, join) = (k.m.new_block(), k.m.new_block(), k.m.new_block());
        k.m.terminate(k.b, Term::CondBr(c, then, other));
        k.m.terminate(then, Term::Br(join));
        k.m.terminate(other, Term::Br(join));
        k.m.terminate(join, Term::Ret);
        Diamond {
            k,
            x,
            y,
            c,
            then,
            other,
            join,
        }
    }

    #[test]
    fn raw_srv_reuse_requires_dominance_and_an_unbroken_memory_region() {
        for (uav, write, back_edge, different_offset, same) in [
            (false, false, false, false, true),
            (false, true, false, false, false),
            (false, false, true, false, false),
            (true, false, false, false, false),
            (false, false, false, true, false),
        ] {
            let Diamond {
                k: Kit {
                    mut m, b, writes, ..
                },
                then,
                other,
                join,
                x,
                y,
                c,
            } = diamond();
            let i32t = m.int(32);
            let props = m.named_struct("dx.types.ResourceProperties", vec![i32t, i32t]);
            let ty = m.func_ty(i32t, vec![i32t, i32t, props]);
            let annotate = m.function("dx.op.annotateHandle", ty, Some(Attr::ReadNone), false);
            let ty = m.func_ty(i32t, vec![i32t, i32t, i32t]);
            let load = m.function("dx.op.rawBufferLoad.i32", ty, Some(Attr::ReadOnly), false);
            let (op, zero) = (m.i32(216), m.i32(0));
            let kind = m.i32(if uav { 0x100b } else { 11 });
            let desc = m.aggregate(props, &[kind, zero]);
            let h = m.call(b, annotate, vec![op, x, desc]);
            let op = m.i32(139);
            let first = m.call(b, load, vec![op, h, x]);
            if write {
                m.call(other, writes, vec![x, y]);
            }
            if back_edge {
                let tail = m.new_block();
                m.terminate(join, Term::CondBr(c, then, tail));
                m.terminate(tail, Term::Ret);
                // The next iteration observes this store before reaching join.
                m.call(then, writes, vec![y, x]);
            }
            let second = m.call(
                join,
                load,
                vec![op, h, if different_offset { y } else { x }],
            );
            m.call(join, writes, vec![first, second]);
            m.optimise(DOM_LOADS);
            assert_eq!(
                stores(&m, join),
                [vec![first, if same { first } else { second }]]
            );
        }
    }

    #[test]
    fn profile_wide_loads_coalesces_aligned_add_or_offsets() {
        let mut s = crate::emit::shader::Shader::new(false);
        let b = s.entry;
        let h = s.root_srv_handle(3);
        let undef = s.m.undef(s.t.i32);
        let k4 = s.m.i32(4);
        let k8 = s.m.i32(8);
        let k12 = s.m.i32(12);
        let k16 = s.m.i32(16);
        let m1 = s.m.i8(1);

        let tid = s.op(b, "threadIdInGroup.i32", Attr::ReadNone, s.t.i32, 95, &[k4]);
        // (tid << 4) is 16-byte aligned; ((tid << 4) + 16) | 4 / 8 / 12 reassociates
        // cleanly under WideLoads into contiguous offsets 16, 20, 24, 28 -> single mask=15.
        let aligned = s.m.bin(b, Bin::Shl, tid, k4);
        let base = s.m.bin(b, Bin::Add, aligned, k16);
        let a0 = base;
        let a1 = s.m.bin(b, Bin::Or, base, k4);
        let a2 = s.m.bin(b, Bin::Or, base, k8);
        let a3 = s.m.bin(b, Bin::Or, base, k12);

        let l0 = s.op(
            b,
            "rawBufferLoad.f32",
            Attr::ReadOnly,
            s.t.res_ret,
            139,
            &[h, a0, undef, m1, k4],
        );
        let l1 = s.op(
            b,
            "rawBufferLoad.f32",
            Attr::ReadOnly,
            s.t.res_ret,
            139,
            &[h, a1, undef, m1, k4],
        );
        let l2 = s.op(
            b,
            "rawBufferLoad.f32",
            Attr::ReadOnly,
            s.t.res_ret,
            139,
            &[h, a2, undef, m1, k4],
        );
        let l3 = s.op(
            b,
            "rawBufferLoad.f32",
            Attr::ReadOnly,
            s.t.res_ret,
            139,
            &[h, a3, undef, m1, k4],
        );
        let e0 = s.m.extract(b, l0, 0);
        let e1 = s.m.extract(b, l1, 0);
        let e2 = s.m.extract(b, l2, 0);
        let e3 = s.m.extract(b, l3, 0);
        let s01 = s.m.bin(b, Bin::Add, e0, e1);
        let s23 = s.m.bin(b, Bin::Add, e2, e3);
        let sum = s.m.bin(b, Bin::Add, s01, s23);
        let ptr = s.m.global("out", s.t.f32, 3);
        s.m.store(b, ptr, sum);
        s.m.terminate(b, Term::Ret);

        s.m.optimise_with_profile(DEAD | FOLD | LOADS | WIDE, OptProfile::WideLoads);

        let loads: Vec<V> = s.m.blocks[b]
            .body
            .iter()
            .copied()
            .filter(|&id| matches!(&s.m.insts[id as usize].op, Op::Call(f, _) if s.m.funcs[*f as usize].name == "dx.op.rawBufferLoad.f32"))
            .map(V::Inst)
            .collect();
        assert_eq!(
            loads.len(),
            1,
            "expected 4 aligned add/or loads to coalesce into 1"
        );
        let args = s.m.call_args(loads[0], "dx.op.rawBufferLoad.f32").unwrap();
        assert_eq!(s.m.int_k(args[4]), Some((8, 15)));
    }

    #[test]
    fn gfx_reg_sinks_pixel_stage_input_into_branch() {
        let mut s = crate::emit::shader::Shader::new(true);
        let b0 = s.entry;
        let b1 = s.m.new_block();
        let b2 = s.m.new_block();

        let k0 = s.m.i32(0);
        let k0_8 = s.m.i8(0);
        let undef = s.m.undef(s.t.i32);
        let cond_ptr = s.m.global("cond", s.t.i32, 3);
        let cond_v = s.m.load(b0, cond_ptr);
        let cond = s.m.cmp(b0, pred::NE, cond_v, k0);
        let inp = s.op(
            b0,
            "loadInput.f32",
            Attr::ReadNone,
            s.t.f32,
            4,
            &[k0, k0, k0_8, undef],
        );
        s.m.terminate(b0, Term::CondBr(cond, b1, b2));

        let void = s.t.void;
        s.op(
            b1,
            "storeOutput.f32",
            Attr::NoUnwind,
            void,
            5,
            &[k0, k0, k0_8, inp],
        );
        s.m.terminate(b1, Term::Br(b2));
        s.m.terminate(b2, Term::Ret);

        s.m.optimise_with_profile(DEAD | FOLD | REUSE | REGISTERS, OptProfile::Balanced);

        let in_b0 = s.m.blocks[b0]
            .body
            .iter()
            .filter(|&&id| matches!(&s.m.insts[id as usize].op, Op::Call(f, _) if s.m.funcs[*f as usize].name == "dx.op.loadInput.f32"))
            .count();
        let in_b1 = s.m.blocks[b1]
            .body
            .iter()
            .filter(|&&id| matches!(&s.m.insts[id as usize].op, Op::Call(f, _) if s.m.funcs[*f as usize].name == "dx.op.loadInput.f32"))
            .count();
        assert_eq!(in_b0, 0);
        assert_eq!(in_b1, 1);
    }
}
