//! What the lanes of a wave share ([`super::WAVES`]): the values that are
//! one value in every lane of a host wave, the reads of another lane's
//! value they make needless (a first-lane read of a value every lane has,
//! a handle indexed alike by every lane marked as indexed apart), the loops
//! that take one lane's turn at a time over values no turn changes, and the
//! barriers that fence nothing.
//!
//! From vodka `crates/larp-shader/src/emit/bitcode/opt.rs` (`WaveUniform`,
//! `wave_uniformity`, `wave_uniformity_impl`, `is_helper_lane`,
//! `uniform_value`, `uniform_inst`, `fold_uniform_wave_reads`,
//! `wave_rlf_arg`, `strip_rlf_eq`, `flatten_bool_and`,
//! `collect_negated_conjuncts`, `collapse_invariant_wave_waterfalls`,
//! `instruction_uses`, `barrier_mode`, `dedup_barriers`,
//! `narrow_barrier_modes`), kept in its shape; what vodka switches by
//! `LARP_WAVE_UNIFORM_OPT` is as it has it by default.

use super::super::{Bin, Const, Module, Op, Term, V, for_each_operand, pred, successors};
use super::{Effect, map_operands, resolve};

/// What [`Module::wave_uniformity`] proved: the values that are one value
/// in every lane of a host wave that computes them together, and where
/// that still holds of the lanes that read them.
pub(super) struct WaveUniform {
    /// By instruction: one value in every lane that runs the instruction
    /// at the same time.
    pub(super) uni: Vec<bool>,
    /// By instruction: its block (`usize::MAX`: in none).
    pub(super) block_of: Vec<usize>,
    /// By block: the loops (indices of `apart`) it is in.
    pub(super) loops_of: Vec<Vec<u32>>,
    /// By loop: its blocks.
    pub(super) loops: Vec<Vec<bool>>,
    /// By loop: its lanes may go round it or leave it apart (a branch in
    /// it is on a condition the lanes do not share).
    pub(super) apart: Vec<bool>,
}

impl WaveUniform {
    /// Whether a value made in block `made` is, in block `read`, the value
    /// each lane there made at the same time: not when `made` is in a loop
    /// that `read` is outside of and that the lanes may go round apart.
    pub(super) fn together(&self, made: usize, read: usize) -> bool {
        made == read
            || made == usize::MAX
            || read == usize::MAX
            || !self.loops_of[made]
                .iter()
                .any(|&l| self.apart[l as usize] && !self.loops[l as usize][read])
    }

    /// Whether `v` is one value in every lane of a wave that reads it in
    /// block `read`.
    pub(super) fn at(&self, v: V, read: usize) -> bool {
        match v {
            V::Const(_) | V::Global(_) | V::Func(_) => true,
            V::Inst(i) => self.uni[i as usize] && self.together(self.block_of[i as usize], read),
        }
    }
}

impl Module {
    /// Whether the analysis follows loops (vodka's `LARP_WAVE_UNIFORM_OPT`,
    /// on by default; a test can turn it off), and whether the host is
    /// NVIDIA's.
    pub(super) fn wave_uniform_mode(&self) -> (bool, bool) {
        self.wave_uniform
            .unwrap_or_else(|| (true, crate::emit::lower::host_nvidia()))
    }

    pub(super) fn barrier_mode(&self, inst_idx: u32) -> Option<u32> {
        let Op::Call(f, args) = &self.insts[inst_idx as usize].op else {
            return None;
        };
        if self.funcs[*f as usize].name == "dx.op.barrier"
            && let Some(&mode) = args.get(1)
            && let Some((_, bits)) = self.int_k(mode)
        {
            return Some(bits as u32);
        }
        None
    }

    /// Drops redundant back-to-back `dx.op.barrier` calls within a block when no
    /// memory read or write stands between them and one barrier's fence flags cover the other.
    pub(super) fn dedup_barriers(&mut self) {
        let effects = self.effects();
        for b in 0..self.blocks.len() {
            if self.blocks[b].body.len() < 2 {
                continue;
            }
            let mut body = std::mem::take(&mut self.blocks[b].body);
            let mut keep = vec![true; body.len()];
            let mut last: Option<(usize, u32)> = None;
            let mut changed = false;
            for (pos, &inst_idx) in body.iter().enumerate() {
                if let Some(mode) = self.barrier_mode(inst_idx) {
                    if let Some((prev_pos, prev_mode)) = last {
                        if (prev_mode & mode) == mode {
                            keep[pos] = false;
                            changed = true;
                        } else if (prev_mode & mode) == prev_mode {
                            keep[prev_pos] = false;
                            last = Some((pos, mode));
                            changed = true;
                        } else {
                            last = Some((pos, mode));
                        }
                    } else {
                        last = Some((pos, mode));
                    }
                } else {
                    let sync_break = match &self.insts[inst_idx as usize].op {
                        Op::Load(..) | Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) => true,
                        Op::Call(f, _) => {
                            self.funcs[*f as usize].name == "dx.op.barrier"
                                || matches!(
                                    self.class(&effects, inst_idx),
                                    Effect::Reads | Effect::Writes
                                )
                        }
                        _ => false,
                    };
                    if sync_break {
                        last = None;
                    }
                }
            }
            if changed {
                let mut k = 0;
                body.retain(|_| {
                    let r = keep[k];
                    k += 1;
                    r
                });
            }
            self.blocks[b].body = body;
        }
    }

    /// Strips `UAVFenceGlobal` (`2`) / `UAVFenceThreadGroup` (`4`) from `dx.op.barrier`
    /// calls that no global UAV write/atomic can reach along any CFG path.
    pub(super) fn narrow_barrier_modes(&mut self) {
        let nb = self.blocks.len();
        if nb == 0 {
            return;
        }
        let effects = self.effects();
        let is_uav_write = |inst_idx: u32| -> bool {
            let Op::Call(f, _) = self.insts[inst_idx as usize].op else {
                return false;
            };
            effects[f as usize] == Effect::Writes && self.funcs[f as usize].name != "dx.op.barrier"
        };

        let mut has_any_uav_barrier = false;
        let mut block_writes = vec![false; nb];
        for (b, blk) in self.blocks.iter().enumerate() {
            for &inst_idx in &blk.body {
                if let Some(mode) = self.barrier_mode(inst_idx) {
                    if mode & 6 != 0 {
                        has_any_uav_barrier = true;
                    }
                } else if is_uav_write(inst_idx) {
                    block_writes[b] = true;
                }
            }
        }
        if !has_any_uav_barrier {
            return;
        }

        let mut in_dirty = vec![false; nb];
        let mut out_dirty = block_writes.clone();
        let mut queue: Vec<usize> = (0..nb).filter(|&b| out_dirty[b]).collect();
        while let Some(b) = queue.pop() {
            for &s in &*successors(self.blocks[b].term) {
                if s < nb && !in_dirty[s] {
                    in_dirty[s] = true;
                    if !out_dirty[s] {
                        out_dirty[s] = true;
                        queue.push(s);
                    }
                }
            }
        }

        let mut to_narrow: Vec<(u32, u32)> = Vec::new();
        for (b, blk) in self.blocks.iter().enumerate() {
            let mut dirty = in_dirty[b];
            for &inst_idx in &blk.body {
                if let Some(mode) = self.barrier_mode(inst_idx) {
                    if !dirty && (mode & 6) != 0 {
                        let narrowed = mode & !6;
                        if narrowed != 0 {
                            to_narrow.push((inst_idx, narrowed));
                        }
                    }
                } else if is_uav_write(inst_idx) {
                    dirty = true;
                }
            }
        }
        for (inst_idx, narrowed) in to_narrow {
            let mode_v = self.i32(narrowed);
            if let Op::Call(_, ref mut args) = self.insts[inst_idx as usize].op
                && args.len() > 1
            {
                args[1] = mode_v;
            }
        }
    }

    pub(super) fn instruction_uses(&self) -> Vec<u32> {
        let mut uses = vec![0u32; self.insts.len()];
        for blk in &self.blocks {
            for &id in blk.phis.iter().chain(&blk.body) {
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(u) = v {
                        uses[u as usize] += 1;
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(c), _, _)) = blk.term {
                uses[c as usize] += 1;
            }
        }
        uses
    }

    pub(super) fn uniform_value(&self, v: V, uniform: &[bool]) -> bool {
        match v {
            V::Const(c) => self.consts[c as usize].1 != Const::Undef,
            V::Inst(i) => uniform[i as usize],
            _ => false,
        }
    }

    /// Track values that agree even when lanes arrive by different paths.
    /// A join of distinct values, an input, or a lane-dependent call is unknown.
    pub(super) fn uniform_inst(&self, i: u32, uniform: &[bool], read_only: bool) -> bool {
        let same = |v| self.uniform_value(v, uniform);
        match &self.insts[i as usize].op {
            Op::Bin(_, a, b) | Op::Cmp(_, a, b) => same(*a) && same(*b),
            Op::Cast(_, a) | Op::Extract(a, _) => same(*a),
            Op::Select(c, a, b) => same(*c) && same(*a) && same(*b),
            Op::Call(f, args) => {
                let name = self.funcs[*f as usize]
                    .name
                    .strip_prefix("dx.op.")
                    .unwrap_or("");
                match name.split_once('.').map_or(name, |(class, _)| class) {
                    "unary" => {
                        // Derivatives depend on neighbouring lanes even with readnone.
                        args.first()
                            .and_then(|&code| self.int_value(code))
                            .is_some_and(|code| matches!(code, 6..=7 | 12..=29))
                            && args.iter().copied().all(same)
                    }
                    "binary"
                    | "tertiary"
                    | "unaryBits"
                    | "isSpecialFloat"
                    | "legacyF16ToF32"
                    | "legacyF32ToF16"
                    | "groupId"
                    | "createHandleFromBinding"
                    | "createHandleFromHeap"
                    | "annotateHandle"
                    | "cbufferLoadLegacy" => args.iter().copied().all(same),
                    "rawBufferLoad" | "bufferLoad" if self.fixed_read(i, read_only) => {
                        // Raw loads have an unused element offset, represented by undef.
                        args.iter().enumerate().all(|(n, &v)| same(v)
                            || (n == 3 && name.starts_with("rawBufferLoad.")
                                && matches!(v, V::Const(c) if self.consts[c as usize].1 == Const::Undef)))
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    pub(super) fn wave_uniformity(&self) -> WaveUniform {
        self.wave_uniformity_impl(false)
    }

    fn is_helper_lane(&self, v: V) -> bool {
        self.call_args(v, "dx.op.isHelperLane.i1")
            .is_some_and(|a| a.first().and_then(|&op| self.int_value(op)) == Some(221))
    }

    fn wave_uniformity_impl(&self, active_only: bool) -> WaveUniform {
        let strict = self.wave_uniform_mode().0;
        let ni = self.insts.len();
        let nb = self.blocks.len();
        let mut uni = vec![false; ni];
        let tree = (!self.blocks.is_empty()).then(|| self.dominator_tree());
        let mut def_block = vec![usize::MAX; ni];
        let mut block_of = vec![usize::MAX; ni];
        for (b, blk) in self.blocks.iter().enumerate() {
            for &p in &blk.phis {
                def_block[p as usize] = b;
            }
            for &i in blk.phis.iter().chain(&blk.body) {
                block_of[i as usize] = b;
            }
        }
        let mut loops: Vec<Vec<bool>> = Vec::new();
        let mut loops_of: Vec<Vec<u32>> = vec![Vec::new(); nb];
        if strict && let Some(tree) = &tree {
            let mut work = Vec::new();
            for &h in &tree.order {
                let tails: Vec<usize> = tree.preds[h]
                    .iter()
                    .copied()
                    .filter(|&p| p < nb && Self::dominates(&tree.idom, h, p))
                    .collect();
                if tails.is_empty() {
                    continue;
                }
                let mut inside = vec![false; nb];
                inside[h] = true;
                work.clear();
                for t in tails {
                    if !inside[t] {
                        inside[t] = true;
                        work.push(t);
                    }
                }
                while let Some(b) = work.pop() {
                    for &q in &tree.preds[b] {
                        if q < nb && !inside[q] {
                            inside[q] = true;
                            work.push(q);
                        }
                    }
                }
                for b in (0..nb).filter(|&b| inside[b]) {
                    loops_of[b].push(loops.len() as u32);
                }
                loops.push(inside);
            }
        }
        let mut state = WaveUniform {
            uni: Vec::new(),
            block_of,
            loops_of,
            loops,
            apart: Vec::new(),
        };
        state.apart = vec![false; state.loops.len()];
        let op_uniform = |id: u32, uni: &[bool], state: &WaveUniform| -> bool {
            let here = state.block_of[id as usize];
            let is_u_at = |v: V, read: usize| match v {
                V::Const(_) | V::Global(_) | V::Func(_) => true,
                V::Inst(i) => {
                    uni[i as usize] && (!strict || state.together(state.block_of[i as usize], read))
                }
            };
            let is_u = |v: V| is_u_at(v, here);
            match &self.insts[id as usize].op {
                Op::Bin(_, a, b) | Op::Cmp(_, a, b) => is_u(*a) && is_u(*b),
                Op::Cast(_, v) | Op::Extract(v, _) => is_u(*v),
                Op::Select(c, t, f) => {
                    ((is_u(*t) && is_u(*f))
                        && (is_u(*c)
                            || self.wave_rlf_arg(*t) == Some(*f)
                            || self.wave_rlf_arg(*f) == Some(*t)))
                        || (active_only
                            && ((self.is_helper_lane(*c) && is_u(*f))
                                || (self.bool_not(*c).is_some_and(|nc| self.is_helper_lane(nc))
                                    && is_u(*t))))
                }
                Op::Phi(incoming) => {
                    let Some(ref tree) = tree else {
                        return false;
                    };
                    let b = def_block[id as usize];
                    if b == usize::MAX || b == 0 || tree.idom[b] == usize::MAX {
                        return false;
                    }
                    if !incoming
                        .iter()
                        .all(|&(v, from)| is_u_at(v, if from < nb { from } else { here }))
                    {
                        return false;
                    }
                    let n_blocks = self.blocks.len();
                    let mut visited = vec![false; n_blocks];
                    let mut can_escape = vec![false; n_blocks];
                    let mut region = Vec::new();
                    let mut stack = Vec::new();
                    for &(_, pred) in incoming {
                        if pred >= n_blocks || tree.idom[pred] == usize::MAX {
                            return false;
                        }
                        let stop = if Self::dominates(&tree.idom, b, pred) {
                            b
                        } else {
                            tree.idom[b]
                        };
                        for &u in &region {
                            visited[u] = false;
                            can_escape[u] = false;
                        }
                        region.clear();
                        stack.clear();
                        stack.push(pred);
                        visited[pred] = true;
                        region.push(pred);
                        while let Some(x) = stack.pop() {
                            if x == stop {
                                continue;
                            }
                            if x == 0 {
                                return false;
                            }
                            for &p in &tree.preds[x] {
                                if !visited[p] {
                                    visited[p] = true;
                                    region.push(p);
                                    stack.push(p);
                                }
                            }
                        }
                        let mut changed_esc = true;
                        while changed_esc {
                            changed_esc = false;
                            for &u in &region {
                                if u == pred || u == stop || can_escape[u] {
                                    continue;
                                }
                                let escapes = successors(self.blocks[u].term).iter().any(|&s| {
                                    !visited[s]
                                        || (stop == b && s == stop)
                                        || (s != pred && s != stop && can_escape[s])
                                });
                                if escapes {
                                    can_escape[u] = true;
                                    changed_esc = true;
                                }
                            }
                        }
                        for &x in &region {
                            let Some(Term::CondBr(c, t, f)) = self.blocks[x].term else {
                                continue;
                            };
                            if is_u_at(c, x) {
                                continue;
                            }
                            if x == pred || x == stop {
                                return false;
                            }
                            if !visited[t]
                                || !visited[f]
                                || (stop == b && (t == stop || f == stop))
                                || can_escape[t]
                                || can_escape[f]
                            {
                                return false;
                            }
                        }
                    }
                    true
                }
                Op::Call(f, args) => {
                    let Some(func) = self.funcs.get(*f as usize) else {
                        return false;
                    };
                    let name = func.name.as_str();
                    let short = name.strip_prefix("dx.op.").unwrap_or(name);
                    if short.starts_with("groupId.")
                        || short.starts_with("waveReadLaneFirst.")
                        || short.starts_with("waveActiveAllEqual.")
                        || short.starts_with("waveActiveOp.")
                        || short.starts_with("waveActiveBit.")
                        || short == "waveAnyTrue"
                        || short == "waveAllTrue"
                        || short == "waveActiveBallot"
                        || short == "createHandleFromBinding"
                    {
                        true
                    } else if short.starts_with("cbufferLoadLegacy.") {
                        args.get(1).is_some_and(|&h| is_u(h))
                            && args.get(2).is_some_and(|&row| is_u(row))
                    } else if short == "createHandleFromHeap" {
                        args.get(3)
                            .is_some_and(|&nu| self.int_k(nu) == Some((1, 0)))
                            || args.get(1).is_some_and(|&idx| is_u(idx))
                    } else if short == "annotateHandle" {
                        args.get(1).is_some_and(|&h| is_u(h))
                    } else if short.starts_with("waveReadLaneAt.") {
                        args.get(2).is_some_and(|&lane| is_u(lane))
                    } else if short.starts_with("rawBufferLoad.") {
                        self.raw_srv_load(id).is_some()
                            && args.get(1).is_some_and(|&h| is_u(h))
                            && args.get(2).is_some_and(|&idx| is_u(idx))
                            && args.get(3).is_none_or(|&off| {
                                matches!(
                                    off,
                                    V::Const(c) if matches!(self.consts[c as usize].1, Const::Undef)
                                ) || is_u(off)
                            })
                    } else if short.starts_with("unary.")
                        || short.starts_with("unaryBits.")
                        || short.starts_with("binary.")
                        || short.starts_with("tertiary.")
                        || short.starts_with("isSpecialFloat.")
                        || short.starts_with("dot")
                    {
                        args.iter().skip(1).all(|&a| is_u(a))
                    } else if strict && (short == "waveGetLaneCount" || short == "waveAllBitCount")
                    {
                        true
                    } else if strict
                        && (short.starts_with("quaternary.")
                            || short.starts_with("legacyF16ToF32")
                            || short.starts_with("legacyF32ToF16")
                            || short == "getDimensions")
                    {
                        args.iter().skip(1).all(|&a| is_u(a))
                    } else {
                        false
                    }
                }
                _ => false,
            }
        };
        for id in 0..self.insts.len() as u32 {
            if state.block_of[id as usize] == usize::MAX {
                continue;
            }
            if matches!(
                self.insts[id as usize].op,
                Op::Bin(..)
                    | Op::Cmp(..)
                    | Op::Cast(..)
                    | Op::Extract(..)
                    | Op::Select(..)
                    | Op::Phi(..)
                    | Op::Call(..)
            ) {
                uni[id as usize] = true;
            }
        }
        loop {
            let mut changed = false;
            for (b, blk) in self.blocks.iter().enumerate() {
                if state.loops_of[b].is_empty() {
                    continue;
                }
                let Some(Term::CondBr(c, _, _)) = blk.term else {
                    continue;
                };
                let shared = match c {
                    V::Inst(i) => uni[i as usize] && state.together(state.block_of[i as usize], b),
                    _ => true,
                };
                if !shared {
                    for &l in &state.loops_of[b] {
                        if !state.apart[l as usize] {
                            state.apart[l as usize] = true;
                            changed = true;
                        }
                    }
                }
            }
            for id in 0..self.insts.len() as u32 {
                if uni[id as usize] && !op_uniform(id, &uni, &state) {
                    uni[id as usize] = false;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        state.uni = uni;
        state
    }

    /// Eliminates `dx.op.waveReadLaneFirst.*(v)` when `v` is provably wave-uniform,
    /// clears `nonUniformIndex` on uniform handles, and folds uniform wave broadcasts.
    pub(super) fn fold_uniform_wave_reads(&mut self) -> bool {
        let (strict, nvidia) = self.wave_uniform_mode();
        let facts = self.wave_uniformity_impl(false);
        let active_facts = (strict && self.pixel_stage).then(|| self.wave_uniformity_impl(true));
        // Keep `nonUniformIndex = true` on handles that feed `dx.op.getDimensions`
        // (directly or via `annotateHandle`) on AMD to prevent driver compiler crashes.
        let mut keep_nu = vec![false; self.insts.len()];
        if !(strict && nvidia) {
            for blk in &self.blocks {
                for &id in &blk.body {
                    let Some(inst) = self.insts.get(id as usize) else {
                        continue;
                    };
                    if let Op::Call(f, args) = &inst.op
                        && self
                            .funcs
                            .get(*f as usize)
                            .is_some_and(|func| func.name == "dx.op.getDimensions")
                        && let Some(&V::Inst(mut h)) = args.get(1)
                    {
                        if let Some(slot) = keep_nu.get_mut(h as usize) {
                            *slot = true;
                        }
                        if let Some(h_inst) = self.insts.get(h as usize)
                            && let Op::Call(af, aargs) = &h_inst.op
                            && self
                                .funcs
                                .get(*af as usize)
                                .is_some_and(|func| func.name == "dx.op.annotateHandle")
                            && let Some(&V::Inst(inner)) = aargs.get(1)
                        {
                            h = inner;
                            if let Some(slot) = keep_nu.get_mut(h as usize) {
                                *slot = true;
                            }
                        }
                    }
                }
            }
        }
        let folds_broadcasts = strict && !self.pixel_stage;
        let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
        let mut clear_nu: Vec<(usize, usize)> = Vec::new();
        let mut all_equal: Vec<usize> = Vec::new();
        let mut any_repl = false;
        for (id, inst) in self.insts.iter().enumerate() {
            let here = facts.block_of[id];
            if here == usize::MAX {
                continue;
            }
            if let Some(ref af) = active_facts
                && let Op::Select(c, t, f) = inst.op
            {
                if self.is_helper_lane(c) && self.wave_rlf_arg(f) == Some(t) && af.at(t, here) {
                    repl[id] = Some(t);
                    any_repl = true;
                    continue;
                }
                if self.bool_not(c).is_some_and(|nc| self.is_helper_lane(nc))
                    && self.wave_rlf_arg(t) == Some(f)
                    && af.at(f, here)
                {
                    repl[id] = Some(f);
                    any_repl = true;
                    continue;
                }
            }
            let Op::Call(f, args) = &inst.op else {
                continue;
            };
            let is_u = |v: V| {
                if strict {
                    facts.at(v, here)
                } else {
                    facts.at(v, usize::MAX)
                }
            };
            let code = args.first().and_then(|&op| self.int_k(op)).map(|(_, k)| k);
            let lit = |n: usize| args.get(n).and_then(|&v| self.int_k(v)).map(|(_, k)| k);
            let name = self.funcs[*f as usize].name.as_str();
            let short = name.strip_prefix("dx.op.").unwrap_or("");
            if short.starts_with("waveReadLaneFirst.")
                && code == Some(118)
                && let Some(&arg) = args.get(1)
                && is_u(arg)
            {
                repl[id] = Some(arg);
                any_repl = true;
            } else if short == "createHandleFromHeap"
                && !keep_nu[id]
                && let Some(&idx) = args.get(1)
                && let Some(&nu) = args.get(3)
                && self.int_k(nu) == Some((1, 1))
                && is_u(idx)
            {
                clear_nu.push((id, 3));
            } else if strict
                && short == "createHandleFromBinding"
                && !keep_nu[id]
                && let Some(&idx) = args.get(2)
                && let Some(&nu) = args.get(3)
                && self.int_k(nu) == Some((1, 1))
                && is_u(idx)
            {
                clear_nu.push((id, 3));
            } else if folds_broadcasts
                && let Some(&arg) = args.get(1)
                && is_u(arg)
            {
                let same = match (short.split('.').next().unwrap_or(""), code) {
                    ("waveReadLaneAt", Some(117)) => args.len() == 3,
                    ("waveAnyTrue", Some(113)) | ("waveAllTrue", Some(114)) => args.len() == 2,
                    ("waveActiveBit", Some(120)) => {
                        args.len() == 3 && matches!(lit(2), Some(0 | 1))
                    }
                    ("waveActiveOp", Some(119)) => args.len() == 4 && matches!(lit(2), Some(2 | 3)),
                    _ => false,
                };
                if same && self.type_of(arg) == inst.ty {
                    repl[id] = Some(arg);
                    any_repl = true;
                } else if short.starts_with("waveActiveAllEqual.")
                    && code == Some(115)
                    && args.len() == 2
                {
                    all_equal.push(id);
                }
            }
        }
        if !all_equal.is_empty() {
            let yes = self.bool(true);
            for id in all_equal {
                if self.insts[id].ty == self.type_of(yes) {
                    repl[id] = Some(yes);
                    any_repl = true;
                }
            }
        }
        if !any_repl && clear_nu.is_empty() {
            return false;
        }
        if !clear_nu.is_empty() {
            let f_false = self.bool(false);
            for (id, flag) in clear_nu {
                if let Op::Call(_, ref mut args) = self.insts[id].op {
                    args[flag] = f_false;
                }
            }
        }
        if any_repl {
            for inst in &mut self.insts {
                map_operands(&mut inst.op, |v| resolve(&repl, v));
            }
            for blk in &mut self.blocks {
                if let Some(Term::CondBr(c, t, f)) = blk.term {
                    blk.term = Some(Term::CondBr(resolve(&repl, c), t, f));
                }
            }
        }
        true
    }

    pub(super) fn wave_rlf_arg(&self, v: V) -> Option<V> {
        let V::Inst(id) = v else { return None };
        let Op::Call(f, args) = &self.insts[id as usize].op else {
            return None;
        };
        if self.funcs[*f as usize]
            .name
            .starts_with("dx.op.waveReadLaneFirst.")
            && args
                .first()
                .is_some_and(|&op| self.int_k(op) == Some((32, 118)))
        {
            args.get(1).copied()
        } else {
            None
        }
    }

    /// Checks that `rlf_v`, after replacing `dx.op.waveReadLaneFirst(118, arg)`
    /// calls inside `hdr` with `arg`, is structurally equal to loop-invariant `inv_v`.
    fn strip_rlf_eq(&self, in_hdr: &[bool], rlf_v: V, inv_v: V, depth: u8) -> bool {
        if depth > 16 {
            return false;
        }
        if let Some(arg) = self.wave_rlf_arg(rlf_v) {
            return self.strip_rlf_eq(in_hdr, arg, inv_v, depth + 1);
        }
        if let V::Inst(ri) = rlf_v
            && let Op::Select(_, t, f) = &self.insts[ri as usize].op
            && (self.wave_rlf_arg(*t) == Some(*f) || self.wave_rlf_arg(*f) == Some(*t))
        {
            let inner = if self.wave_rlf_arg(*t) == Some(*f) {
                *f
            } else {
                *t
            };
            return self.strip_rlf_eq(in_hdr, inner, inv_v, depth + 1);
        }
        if let (Some(ka), Some(kb)) = (self.int_k(rlf_v), self.int_k(inv_v)) {
            return ka == kb;
        }
        if let V::Inst(ri) = rlf_v
            && !in_hdr[ri as usize]
        {
            return rlf_v == inv_v;
        }
        let (V::Inst(ri), V::Inst(ii)) = (rlf_v, inv_v) else {
            return rlf_v == inv_v;
        };
        if in_hdr[ii as usize] {
            return false;
        }
        match (&self.insts[ri as usize].op, &self.insts[ii as usize].op) {
            (Op::Cast(ca, xa), Op::Cast(cb, xb)) => {
                ca == cb && self.strip_rlf_eq(in_hdr, *xa, *xb, depth + 1)
            }
            (Op::Extract(xa, ia), Op::Extract(xb, ib)) => {
                ia == ib && self.strip_rlf_eq(in_hdr, *xa, *xb, depth + 1)
            }
            (Op::Bin(oa, la, ra), Op::Bin(ob, lb, rb)) if oa == ob => {
                let direct = self.strip_rlf_eq(in_hdr, *la, *lb, depth + 1)
                    && self.strip_rlf_eq(in_hdr, *ra, *rb, depth + 1);
                if direct {
                    return true;
                }
                matches!(oa, Bin::Add | Bin::Mul | Bin::And | Bin::Or | Bin::Xor)
                    && self.strip_rlf_eq(in_hdr, *la, *rb, depth + 1)
                    && self.strip_rlf_eq(in_hdr, *ra, *lb, depth + 1)
            }
            (Op::Cmp(pa, la, ra), Op::Cmp(pb, lb, rb)) if pa == pb => {
                let direct = self.strip_rlf_eq(in_hdr, *la, *lb, depth + 1)
                    && self.strip_rlf_eq(in_hdr, *ra, *rb, depth + 1);
                if direct {
                    return true;
                }
                matches!(
                    *pa,
                    pred::EQ | pred::NE | pred::OEQ | pred::ONE | pred::UEQ | pred::UNE
                ) && self.strip_rlf_eq(in_hdr, *la, *rb, depth + 1)
                    && self.strip_rlf_eq(in_hdr, *ra, *lb, depth + 1)
            }
            (Op::Select(ca, ta, fa), Op::Select(cb, tb, fb)) => {
                self.strip_rlf_eq(in_hdr, *ca, *cb, depth + 1)
                    && self.strip_rlf_eq(in_hdr, *ta, *tb, depth + 1)
                    && self.strip_rlf_eq(in_hdr, *fa, *fb, depth + 1)
            }
            _ => false,
        }
    }

    fn flatten_bool_and(&self, v: V, out: &mut Vec<V>, depth: u8) {
        if depth < 16
            && let V::Inst(id) = v
            && let Op::Bin(Bin::And, a, b) = self.insts[id as usize].op
        {
            self.flatten_bool_and(a, out, depth + 1);
            self.flatten_bool_and(b, out, depth + 1);
            return;
        }
        out.push(v);
    }

    fn collect_negated_conjuncts(&self, v: V, out: &mut Vec<V>, depth: u8) -> bool {
        if depth > 16 {
            return false;
        }
        let V::Inst(id) = v else { return false };
        match self.insts[id as usize].op {
            Op::Bin(Bin::Xor, a, b) => {
                if self.int_k(b) == Some((1, 1)) {
                    self.flatten_bool_and(a, out, 0);
                    true
                } else if self.int_k(a) == Some((1, 1)) {
                    self.flatten_bool_and(b, out, 0);
                    true
                } else {
                    false
                }
            }
            Op::Select(cond, t, f) if self.int_k(f) == Some((1, 1)) => {
                self.flatten_bool_and(cond, out, 0);
                self.collect_negated_conjuncts(t, out, depth + 1)
            }
            Op::Select(cond, t, f) if self.int_k(t) == Some((1, 1)) => {
                let V::Inst(cid) = cond else { return false };
                let Op::Bin(Bin::Xor, a, b) = self.insts[cid as usize].op else {
                    return false;
                };
                if self.int_k(b) == Some((1, 1)) {
                    self.flatten_bool_and(a, out, 0);
                } else if self.int_k(a) == Some((1, 1)) {
                    self.flatten_bool_and(b, out, 0);
                } else {
                    return false;
                }
                self.collect_negated_conjuncts(f, out, depth + 1)
            }
            Op::Bin(Bin::Or, a, b) => {
                self.collect_negated_conjuncts(a, out, depth + 1)
                    && self.collect_negated_conjuncts(b, out, depth + 1)
            }
            _ => false,
        }
    }

    /// Collapses single-block `dx.op.waveReadLaneFirst` waterfall
    /// self-loops whose match payload is loop-invariant (pure ALU / reads) and
    /// whose match condition compares `waveReadLaneFirst`-scalarized tuple words
    /// against the lane's own pre-loop tuple over `>= 64` iterations.
    pub(super) fn collapse_invariant_wave_waterfalls(&mut self) -> bool {
        let n_blocks = self.blocks.len();
        if n_blocks < 3 {
            return false;
        }
        let effects = self.effects();
        let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n_blocks];
        for (b, blk) in self.blocks.iter().enumerate() {
            for &s in successors(blk.term).iter() {
                preds[s].push(b);
            }
        }
        let uses = self.instruction_uses();
        let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
        let mut any = false;

        for hdr in 1..n_blocks {
            if preds[hdr].len() != 2 {
                continue;
            }
            let pre = if preds[hdr][0] == hdr && preds[hdr][1] != hdr {
                preds[hdr][1]
            } else if preds[hdr][1] == hdr && preds[hdr][0] != hdr {
                preds[hdr][0]
            } else {
                continue;
            };
            if !matches!(self.blocks[pre].term, Some(Term::Br(t)) if t == hdr) {
                continue;
            }
            let Some(Term::CondBr(cond_v, t_blk, f_blk)) = self.blocks[hdr].term else {
                continue;
            };
            let (cont_on_true, exit_b) = if t_blk == hdr && f_blk != hdr {
                (true, f_blk)
            } else if f_blk == hdr && t_blk != hdr {
                (false, t_blk)
            } else {
                continue;
            };
            if self.blocks[hdr].phis.is_empty() {
                continue;
            }

            // Ensure no writes or unsupported wave/quad ops inside `hdr`.
            let effects_ok =
                self.blocks[hdr]
                    .body
                    .iter()
                    .all(|&id| match self.class(&effects, id) {
                        Effect::Pure | Effect::Reads => true,
                        Effect::Lanes => self.wave_rlf_arg(V::Inst(id)).is_some(),
                        Effect::Writes => false,
                    });
            if !effects_ok {
                continue;
            }

            let mut in_hdr = vec![false; self.insts.len()];
            for &id in self.blocks[hdr].phis.iter().chain(&self.blocks[hdr].body) {
                in_hdr[id as usize] = true;
            }

            let two_arm = |phi_id: u32| -> Option<(V, V)> {
                let Op::Phi(inc) = &self.insts[phi_id as usize].op else {
                    return None;
                };
                if inc.len() != 2 {
                    return None;
                }
                if inc[0].1 == pre && inc[1].1 == hdr {
                    Some((inc[0].0, inc[1].0))
                } else if inc[1].1 == pre && inc[0].1 == hdr {
                    Some((inc[1].0, inc[0].0))
                } else {
                    None
                }
            };

            let mut counter: Option<(u32, u32, u32)> = None;
            let mut acc_phis: Vec<(u32, u32)> = Vec::new();
            let mut match_cond: Option<V> = None;
            let mut phis_ok = true;
            for &phi_id in &self.blocks[hdr].phis {
                let Some((pre_v, back_v)) = two_arm(phi_id) else {
                    phis_ok = false;
                    break;
                };
                if let Some((w, 0)) = self.int_k(pre_v)
                    && let V::Inst(next_id) = back_v
                    && in_hdr[next_id as usize]
                    && let Op::Bin(Bin::Add, a, b) = self.insts[next_id as usize].op
                    && ((a == V::Inst(phi_id) && self.int_k(b) == Some((w, 1)))
                        || (b == V::Inst(phi_id) && self.int_k(a) == Some((w, 1))))
                {
                    if counter.is_some() {
                        phis_ok = false;
                        break;
                    }
                    counter = Some((phi_id, w, next_id));
                    continue;
                }
                let V::Inst(upd_id) = back_v else {
                    phis_ok = false;
                    break;
                };
                let Op::Select(sel_c, _, sel_f) = self.insts[upd_id as usize].op else {
                    phis_ok = false;
                    break;
                };
                if !in_hdr[upd_id as usize] || sel_f != V::Inst(phi_id) {
                    phis_ok = false;
                    break;
                }
                match match_cond {
                    None => match_cond = Some(sel_c),
                    Some(prev_c) if prev_c == sel_c => {}
                    Some(_) => {
                        phis_ok = false;
                        break;
                    }
                }
                acc_phis.push((phi_id, upd_id));
            }
            if !phis_ok {
                continue;
            }
            let Some((i_phi, cnt_w, i_next)) = counter else {
                continue;
            };
            if acc_phis.is_empty() != match_cond.is_none() {
                continue;
            }

            let V::Inst(cond_id) = cond_v else {
                continue;
            };
            let is_bound = |v: V| -> bool {
                let V::Inst(id) = v else { return false };
                let Op::Cmp(p, x, y) = self.insts[id as usize].op else {
                    return false;
                };
                let next_v = V::Inst(i_next);
                if cont_on_true {
                    match (p, x == next_v, y == next_v) {
                        (pred::IULT, true, false) => {
                            self.int_k(y).is_some_and(|(w, k)| w == cnt_w && k >= 64)
                        }
                        (pred::IULE, true, false) => {
                            self.int_k(y).is_some_and(|(w, k)| w == cnt_w && k >= 63)
                        }
                        (pred::IUGT, false, true) => {
                            self.int_k(x).is_some_and(|(w, k)| w == cnt_w && k >= 64)
                        }
                        (pred::IUGE, false, true) => {
                            self.int_k(x).is_some_and(|(w, k)| w == cnt_w && k >= 63)
                        }
                        _ => false,
                    }
                } else {
                    match (p, x == next_v, y == next_v) {
                        (pred::IUGE, true, false) => {
                            self.int_k(y).is_some_and(|(w, k)| w == cnt_w && k >= 64)
                        }
                        (pred::IUGT, true, false) => {
                            self.int_k(y).is_some_and(|(w, k)| w == cnt_w && k >= 63)
                        }
                        (pred::IULE, false, true) => {
                            self.int_k(x).is_some_and(|(w, k)| w == cnt_w && k >= 64)
                        }
                        (pred::IULT, false, true) => {
                            self.int_k(x).is_some_and(|(w, k)| w == cnt_w && k >= 63)
                        }
                        _ => false,
                    }
                }
            };
            let mut conjs = Vec::new();
            let mut branch_ok = false;
            match self.insts[cond_id as usize].op {
                Op::Bin(Bin::And, ca, cb) if cont_on_true => {
                    let no_match = if is_bound(cb) {
                        Some(ca)
                    } else if is_bound(ca) {
                        Some(cb)
                    } else {
                        None
                    };
                    if let (Some(no_match), Some(mc)) = (no_match, match_cond) {
                        self.flatten_bool_and(mc, &mut conjs, 0);
                        let mut neg_conjs = Vec::new();
                        if self.collect_negated_conjuncts(no_match, &mut neg_conjs, 0)
                            && conjs.len() == neg_conjs.len()
                            && conjs.iter().all(|c| neg_conjs.contains(c))
                            && neg_conjs.iter().all(|c| conjs.contains(c))
                        {
                            branch_ok = true;
                        }
                    }
                }
                Op::Bin(Bin::Or, ca, cb) if !cont_on_true => {
                    let pos_match = if is_bound(cb) {
                        Some(ca)
                    } else if is_bound(ca) {
                        Some(cb)
                    } else {
                        None
                    };
                    if let Some(pm) = pos_match {
                        self.flatten_bool_and(pm, &mut conjs, 0);
                        if let Some(mc) = match_cond {
                            let mut mc_conjs = Vec::new();
                            self.flatten_bool_and(mc, &mut mc_conjs, 0);
                            branch_ok = conjs.len() == mc_conjs.len()
                                && conjs.iter().all(|c| mc_conjs.contains(c))
                                && mc_conjs.iter().all(|c| conjs.contains(c));
                        } else {
                            branch_ok = !conjs.is_empty();
                        }
                    }
                }
                _ => {}
            }
            if !branch_ok {
                continue;
            }

            let conjuncts_ok = conjs.iter().all(|&c| {
                let V::Inst(cid) = c else { return false };
                let Op::Cmp(pred::EQ, lhs, rhs) = self.insts[cid as usize].op else {
                    return false;
                };
                let inv_lhs = !matches!(lhs, V::Inst(i) if in_hdr[i as usize]);
                let inv_rhs = !matches!(rhs, V::Inst(i) if in_hdr[i as usize]);
                (inv_rhs && self.strip_rlf_eq(&in_hdr, lhs, rhs, 0))
                    || (inv_lhs && self.strip_rlf_eq(&in_hdr, rhs, lhs, 0))
            });
            if !conjuncts_ok {
                continue;
            }

            if uses[i_phi as usize] != 1 || acc_phis.iter().any(|&(acc, _)| uses[acc as usize] != 1)
            {
                continue;
            }

            let mut is_upd = vec![false; self.insts.len()];
            let mut roots = Vec::new();
            for &(_, upd_id) in &acc_phis {
                is_upd[upd_id as usize] = true;
                let Op::Select(_, val_m, _) = self.insts[upd_id as usize].op else {
                    unreachable!();
                };
                roots.push(val_m);
            }
            let mut ext_uses = vec![0u32; self.insts.len()];
            for &id in self.blocks[hdr].phis.iter().chain(&self.blocks[hdr].body) {
                ext_uses[id as usize] = uses[id as usize];
            }
            for &id in self.blocks[hdr].phis.iter().chain(&self.blocks[hdr].body) {
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(u) = v
                        && in_hdr[u as usize]
                    {
                        ext_uses[u as usize] -= 1;
                    }
                });
            }
            if let Term::CondBr(V::Inst(c), _, _) = self.blocks[hdr].term.unwrap()
                && in_hdr[c as usize]
            {
                ext_uses[c as usize] -= 1;
            }
            if ext_uses[i_phi as usize] != 0
                || ext_uses[i_next as usize] != 0
                || acc_phis.iter().any(|&(acc, _)| ext_uses[acc as usize] != 0)
            {
                continue;
            }
            for &id in &self.blocks[hdr].body {
                if !is_upd[id as usize] && ext_uses[id as usize] > 0 {
                    roots.push(V::Inst(id));
                }
            }

            let mut hoist_mark = vec![false; self.insts.len()];
            let mut stack = roots;
            let mut payload_ok = true;
            while let Some(v) = stack.pop() {
                let V::Inst(id) = v else { continue };
                if !in_hdr[id as usize] || hoist_mark[id as usize] {
                    continue;
                }
                if matches!(self.insts[id as usize].op, Op::Phi(..))
                    || is_upd[id as usize]
                    || matches!(self.class(&effects, id), Effect::Lanes | Effect::Writes)
                {
                    payload_ok = false;
                    break;
                }
                hoist_mark[id as usize] = true;
                for_each_operand(&self.insts[id as usize].op, |op| stack.push(op));
            }
            if !payload_ok {
                continue;
            }

            let hoisted: Vec<u32> = self.blocks[hdr]
                .body
                .iter()
                .copied()
                .filter(|&id| hoist_mark[id as usize])
                .collect();
            self.blocks[pre].body.extend(hoisted);
            for &(_, upd_id) in &acc_phis {
                let Op::Select(_, val_m, _) = self.insts[upd_id as usize].op else {
                    unreachable!();
                };
                repl[upd_id as usize] = Some(val_m);
            }

            self.blocks[pre].term = Some(Term::Br(exit_b));
            for &phi_id in &self.blocks[exit_b].phis {
                if let Op::Phi(inc) = &mut self.insts[phi_id as usize].op {
                    for (_, b) in inc.iter_mut() {
                        if *b == hdr {
                            *b = pre;
                        }
                    }
                }
            }
            self.blocks[hdr].phis.clear();
            self.blocks[hdr].body.clear();
            self.blocks[hdr].term = Some(Term::Ret);
            preds[hdr].clear();
            preds[exit_b].retain(|&p| p != hdr);
            preds[exit_b].push(pre);
            any = true;
        }

        if !any {
            return false;
        }
        for inst in &mut self.insts {
            map_operands(&mut inst.op, |v| resolve(&repl, v));
        }
        for blk in &mut self.blocks {
            if let Some(Term::CondBr(c, t, f)) = blk.term {
                blk.term = Some(Term::CondBr(resolve(&repl, c), t, f));
            }
        }
        true
    }
}
