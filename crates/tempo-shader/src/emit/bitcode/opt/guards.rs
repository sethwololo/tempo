//! Guards ([`super::GUARDS`]): the lowering writes a console register under
//! its lane's condition as a select between the new value and the old, and
//! branches on a condition and then guards each instruction behind the
//! branch with it again. These passes follow what each use of a value
//! needs: a select whose every use sits behind the same condition is one of
//! its sides, trees of selects on one condition are one select, two
//! branches on one condition are one, and a block only one branch leads to
//! goes on in the block before it.
//!
//! From vodka `crates/larp-shader/src/emit/bitcode/opt.rs` (`GuardSet`,
//! `Demand`, `guard_implies`, `guards_imply`, `collect_conjuncts`,
//! `record_demand`, `remove_guarded_selects`, `narrow_guarded_selects`,
//! `simplify_select_trees`, `fold_simple_diamonds`,
//! `fuse_same_cond_diamonds`, `simplify_cfg`, `merge_linear_blocks`,
//! `fold_exec_masks`, `fold_scaled_integer_guards`, `bool_not`,
//! `shadow_cs_relief`), kept in its shape; what vodka switches by
//! `LARP_EXEC_CLEANUP`, `LARP_EXEC_EDGES` and `LARP_SHADOW_CS_RELIEF` is as
//! it has them by default.

use std::collections::{HashMap, HashSet};

use super::super::{
    Bin, Block, Cast, Func, Inst, Module, Op, Term, TypeDef, V, for_each_operand, pred, successors,
};
use super::{Effect, Tree, effect, map_operands, resolve};

/// The conditions (each with the side it holds on) every use of a value
/// sits behind: four at most, the last one replaced by a fifth.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct GuardSet {
    entries: [(V, bool); 4],
    len: u8,
}

impl GuardSet {
    const DUMMY: (V, bool) = (V::Inst(0), false);

    fn empty() -> Self {
        Self {
            entries: [Self::DUMMY; 4],
            len: 0,
        }
    }

    fn single(v: V, holds: bool) -> Self {
        Self {
            entries: [(v, holds), Self::DUMMY, Self::DUMMY, Self::DUMMY],
            len: 1,
        }
    }

    fn slice(&self) -> &[(V, bool)] {
        &self.entries[..self.len as usize]
    }

    fn push(&mut self, v: V, holds: bool) {
        if self.slice().contains(&(v, holds)) {
            return;
        }
        if (self.len as usize) < self.entries.len() {
            self.entries[self.len as usize] = (v, holds);
            self.len += 1;
        } else {
            self.entries[3] = (v, holds);
        }
    }

    fn with(mut self, v: V, holds: bool) -> Self {
        self.push(v, holds);
        self
    }
}

/// Which lanes need a value: none, those some conditions hold in, or all.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Demand {
    #[default]
    Unused,
    When(GuardSet),
    Always,
}

impl Demand {
    fn record(self, demands: &mut [Self], operand: V) {
        if let V::Inst(i) = operand {
            let previous = &mut demands[i as usize];
            if *previous == Self::Unused {
                *previous = self;
            } else if *previous != self && self != Self::Unused {
                *previous = Self::Always;
            }
        }
    }
}

/// The one program vodka keeps the first rule of
/// [`Module::simplify_select_trees`] from (its `LARP_SHADOW_CS_RELIEF`, on
/// by default: the tiled cascades' shadow program with alpha).
fn shadow_cs_relief() -> bool {
    crate::emit::by_hash::current_hash() == 0x922e1d0ee1e19a85
}

impl Module {
    fn guard_implies(&self, guard: V, holds: bool, target: V, depth: u32) -> Option<bool> {
        if guard == target {
            return Some(holds);
        }
        if depth == 0 {
            return None;
        }
        if let Some(op) = self.op_of(guard) {
            match *op {
                Op::Bin(Bin::And, a, b) if holds => {
                    if let Some(r) = self.guard_implies(a, true, target, depth - 1) {
                        return Some(r);
                    }
                    if let Some(r) = self.guard_implies(b, true, target, depth - 1) {
                        return Some(r);
                    }
                }
                Op::Bin(Bin::Or, a, b) if !holds => {
                    if let Some(r) = self.guard_implies(a, false, target, depth - 1) {
                        return Some(r);
                    }
                    if let Some(r) = self.guard_implies(b, false, target, depth - 1) {
                        return Some(r);
                    }
                }
                Op::Bin(Bin::Xor, a, b) => {
                    let inner = match (self.int_k(a), self.int_k(b)) {
                        (None, Some((1, 1))) => Some(a),
                        (Some((1, 1)), None) => Some(b),
                        _ => None,
                    };
                    if let Some(x) = inner
                        && let Some(r) = self.guard_implies(x, !holds, target, depth - 1)
                    {
                        return Some(r);
                    }
                }
                Op::Select(c, t, f) if self.int_bits(self.type_of(guard)) == Some(1) => {
                    let kt = self.int_k(t).map(|k| k.1);
                    let kf = self.int_k(f).map(|k| k.1);
                    if holds {
                        if kt == Some(0) {
                            if let Some(r) = self.guard_implies(c, false, target, depth - 1) {
                                return Some(r);
                            }
                            if let Some(r) = self.guard_implies(f, true, target, depth - 1) {
                                return Some(r);
                            }
                        } else if kf == Some(0) {
                            if let Some(r) = self.guard_implies(c, true, target, depth - 1) {
                                return Some(r);
                            }
                            if let Some(r) = self.guard_implies(t, true, target, depth - 1) {
                                return Some(r);
                            }
                        }
                    } else if kt == Some(1) {
                        if let Some(r) = self.guard_implies(c, false, target, depth - 1) {
                            return Some(r);
                        }
                        if let Some(r) = self.guard_implies(f, false, target, depth - 1) {
                            return Some(r);
                        }
                    } else if kf == Some(1) {
                        if let Some(r) = self.guard_implies(c, true, target, depth - 1) {
                            return Some(r);
                        }
                        if let Some(r) = self.guard_implies(t, false, target, depth - 1) {
                            return Some(r);
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(nt) = self.bool_not(target) {
            return self.guard_implies(guard, holds, nt, depth - 1).map(|v| !v);
        }
        None
    }

    fn guards_imply(&self, gs: &GuardSet, target: V, depth: u32) -> Option<bool> {
        for &(g, h) in gs.slice() {
            if let Some(r) = self.guard_implies(g, h, target, depth) {
                return Some(r);
            }
        }
        if depth > 0
            && let Some(op) = self.op_of(target)
        {
            match *op {
                Op::Bin(Bin::And, a, b) => {
                    let ra = self.guards_imply(gs, a, depth - 1);
                    if ra == Some(false) {
                        return Some(false);
                    }
                    let rb = self.guards_imply(gs, b, depth - 1);
                    if rb == Some(false) {
                        return Some(false);
                    }
                    if ra == Some(true) && rb == Some(true) {
                        return Some(true);
                    }
                }
                Op::Bin(Bin::Or, a, b) => {
                    let ra = self.guards_imply(gs, a, depth - 1);
                    if ra == Some(true) {
                        return Some(true);
                    }
                    let rb = self.guards_imply(gs, b, depth - 1);
                    if rb == Some(true) {
                        return Some(true);
                    }
                    if ra == Some(false) && rb == Some(false) {
                        return Some(false);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn collect_conjuncts(
        &self,
        g: V,
        h: bool,
        out: &mut [(V, bool); 16],
        len: &mut usize,
        depth: u32,
    ) {
        if *len >= out.len() {
            return;
        }
        if !out[..*len].contains(&(g, h)) {
            out[*len] = (g, h);
            *len += 1;
        }
        if depth == 0 || *len >= out.len() {
            return;
        }
        let Some(op) = self.op_of(g) else { return };
        match *op {
            Op::Bin(Bin::And, a, b) if h => {
                self.collect_conjuncts(a, true, out, len, depth - 1);
                self.collect_conjuncts(b, true, out, len, depth - 1);
            }
            Op::Bin(Bin::Or, a, b) if !h => {
                self.collect_conjuncts(a, false, out, len, depth - 1);
                self.collect_conjuncts(b, false, out, len, depth - 1);
            }
            Op::Bin(Bin::Xor, a, b) => match (self.int_k(a), self.int_k(b)) {
                (None, Some((1, 1))) => self.collect_conjuncts(a, !h, out, len, depth - 1),
                (Some((1, 1)), None) => self.collect_conjuncts(b, !h, out, len, depth - 1),
                _ => {}
            },
            Op::Select(c, t, f) if self.int_bits(self.type_of(g)) == Some(1) => {
                let kt = self.int_k(t).map(|k| k.1);
                let kf = self.int_k(f).map(|k| k.1);
                if h {
                    if kt == Some(0) {
                        self.collect_conjuncts(c, false, out, len, depth - 1);
                        self.collect_conjuncts(f, true, out, len, depth - 1);
                    } else if kf == Some(0) {
                        self.collect_conjuncts(c, true, out, len, depth - 1);
                        self.collect_conjuncts(t, true, out, len, depth - 1);
                    }
                } else if kt == Some(1) {
                    self.collect_conjuncts(c, false, out, len, depth - 1);
                    self.collect_conjuncts(f, false, out, len, depth - 1);
                } else if kf == Some(1) {
                    self.collect_conjuncts(c, true, out, len, depth - 1);
                    self.collect_conjuncts(t, false, out, len, depth - 1);
                }
            }
            _ => {}
        }
    }

    fn record_demand(&self, demands: &mut [Demand], demand: Demand, operand: V) {
        let V::Inst(i) = operand else { return };
        let previous = &mut demands[i as usize];
        if *previous == Demand::Unused {
            *previous = demand;
        } else if *previous != demand && demand != Demand::Unused {
            match (*previous, demand) {
                (Demand::When(g1), Demand::When(g2)) => {
                    let mut merged = GuardSet::empty();
                    for &(a, ha) in g1.slice() {
                        if self.guards_imply(&g2, a, 4) == Some(ha) {
                            merged.push(a, ha);
                        }
                    }
                    for &(b, hb) in g2.slice() {
                        if self.guards_imply(&g1, b, 4) == Some(hb) {
                            merged.push(b, hb);
                        }
                    }
                    if merged.len == 0 {
                        let mut c1 = [GuardSet::DUMMY; 16];
                        let mut n1 = 0usize;
                        for &(a, ha) in g1.slice() {
                            self.collect_conjuncts(a, ha, &mut c1, &mut n1, 5);
                        }
                        for &(a, ha) in &c1[..n1] {
                            if self.guards_imply(&g2, a, 5) == Some(ha) {
                                merged.push(a, ha);
                            }
                        }
                    }
                    *previous = if merged.len > 0 {
                        Demand::When(merged)
                    } else {
                        Demand::Always
                    };
                }
                _ => *previous = Demand::Always,
            }
        }
    }

    /// Trace use conditions back from register selects, including through nested
    /// selects, shared ALU expressions, and acyclic `Op::Phi` joins whenever
    /// every use needs the same or implied lanes.
    pub(super) fn remove_guarded_selects(&mut self) -> bool {
        let tree = self.dominator_tree();
        let effects = self.effects();
        let k_false = self.bool(false);
        let k_true = self.bool(true);
        let nb = self.blocks.len();
        let mut rpo_pos = vec![usize::MAX; nb];
        for (pos, &b) in tree.order.iter().enumerate() {
            rpo_pos[b] = pos;
        }
        let mut def_block = vec![usize::MAX; self.insts.len()];
        let mut phi_always = vec![false; nb];
        for &b in &tree.order {
            for &p in &self.blocks[b].phis {
                def_block[p as usize] = b;
            }
            for &id in &self.blocks[b].body {
                def_block[id as usize] = b;
            }
            if tree.preds[b]
                .iter()
                .any(|&pred| rpo_pos[pred] == usize::MAX || rpo_pos[pred] >= rpo_pos[b])
            {
                phi_always[b] = true;
            }
        }
        let mut demands = vec![Demand::Unused; self.insts.len()];
        let mut repl = vec![None; self.insts.len()];
        for &b in &tree.order {
            if let Some(Term::CondBr(c, ..)) = self.blocks[b].term {
                Demand::Always.record(&mut demands, c);
            }
            if phi_always[b] {
                for &p in &self.blocks[b].phis {
                    for_each_operand(&self.insts[p as usize].op, |v| {
                        Demand::Always.record(&mut demands, v);
                    });
                }
            }
        }
        let mut changed = false;
        for &b in tree.order.iter().rev() {
            for &i in self.blocks[b].body.iter().rev() {
                let op = &self.insts[i as usize].op;
                let demand = demands[i as usize];
                if demand == Demand::Unused && !self.has_effect(&effects, i) {
                    continue;
                }
                match *op {
                    Op::Select(c, t, f) => {
                        if let Demand::When(gs) = demand
                            && let Some(c_val) = self.guards_imply(&gs, c, 5)
                        {
                            let chosen = if c_val { t } else { f };
                            self.record_demand(&mut demands, demand, chosen);
                            repl[i as usize] = Some(chosen);
                            changed = true;
                        } else {
                            self.record_demand(&mut demands, demand, c);
                            let dt = match demand {
                                Demand::When(gs) => Demand::When(gs.with(c, true)),
                                _ => Demand::When(GuardSet::single(c, true)),
                            };
                            let df = match demand {
                                Demand::When(gs) => Demand::When(gs.with(c, false)),
                                _ => Demand::When(GuardSet::single(c, false)),
                            };
                            self.record_demand(&mut demands, dt, t);
                            self.record_demand(&mut demands, df, f);
                        }
                    }
                    Op::Bin(Bin::And, a, b_op)
                        if self.int_bits(self.insts[i as usize].ty) == Some(1) =>
                    {
                        if let Demand::When(gs) = demand {
                            if let Some(av) = self.guards_imply(&gs, a, 4) {
                                let chosen = if av { b_op } else { k_false };
                                self.record_demand(&mut demands, demand, chosen);
                                repl[i as usize] = Some(chosen);
                                changed = true;
                                continue;
                            }
                            if let Some(bv) = self.guards_imply(&gs, b_op, 4) {
                                let chosen = if bv { a } else { k_false };
                                self.record_demand(&mut demands, demand, chosen);
                                repl[i as usize] = Some(chosen);
                                changed = true;
                                continue;
                            }
                        }
                        self.record_demand(&mut demands, demand, a);
                        self.record_demand(&mut demands, demand, b_op);
                    }
                    Op::Bin(Bin::Or, a, b_op)
                        if self.int_bits(self.insts[i as usize].ty) == Some(1) =>
                    {
                        if let Demand::When(gs) = demand {
                            if let Some(av) = self.guards_imply(&gs, a, 4) {
                                let chosen = if av { k_true } else { b_op };
                                self.record_demand(&mut demands, demand, chosen);
                                repl[i as usize] = Some(chosen);
                                changed = true;
                                continue;
                            }
                            if let Some(bv) = self.guards_imply(&gs, b_op, 4) {
                                let chosen = if bv { k_true } else { a };
                                self.record_demand(&mut demands, demand, chosen);
                                repl[i as usize] = Some(chosen);
                                changed = true;
                                continue;
                            }
                        }
                        self.record_demand(&mut demands, demand, a);
                        self.record_demand(&mut demands, demand, b_op);
                    }
                    _ => {
                        let operands = if self.propagates_demand(op) {
                            demand
                        } else {
                            Demand::Always
                        };
                        for_each_operand(op, |v| self.record_demand(&mut demands, operands, v));
                    }
                }
            }
            if !phi_always[b] {
                for &p in &self.blocks[b].phis {
                    let d = demands[p as usize];
                    if d == Demand::Unused {
                        continue;
                    }
                    let phi_d = match d {
                        Demand::When(gs) => {
                            let mut kept = GuardSet::empty();
                            for &(g, h) in gs.slice() {
                                let dom_ok = match g {
                                    V::Inst(gi) => {
                                        let gb = def_block[gi as usize];
                                        gb != usize::MAX
                                            && gb != b
                                            && Self::dominates(&tree.idom, gb, b)
                                    }
                                    _ => true,
                                };
                                if dom_ok {
                                    kept.push(g, h);
                                }
                            }
                            if kept.len > 0 {
                                Demand::When(kept)
                            } else {
                                Demand::Always
                            }
                        }
                        other => other,
                    };
                    for_each_operand(&self.insts[p as usize].op, |v| {
                        self.record_demand(&mut demands, phi_d, v);
                    });
                }
            }
        }
        if changed {
            for blk in &mut self.blocks {
                blk.body.retain(|&i| repl[i as usize].is_none());
            }
            self.rewrite_values(&repl);
        }
        changed
    }

    pub(super) fn bool_not(&self, v: V) -> Option<V> {
        let V::Inst(xi) = v else { return None };
        let Op::Bin(Bin::Xor, x, y) = self.insts[xi as usize].op else {
            return None;
        };
        if self.int_k(y) == Some((1, 1)) {
            Some(x)
        } else if self.int_k(x) == Some((1, 1)) {
            Some(y)
        } else {
            None
        }
    }

    pub(super) fn fuse_same_cond_diamonds(&mut self) -> bool {
        let mut any_changed = false;
        for _round in 0..32 {
            if self.blocks.len() < 4 {
                break;
            }
            let tree = self.dominator_tree();
            let effects = self.effects();
            let nb = self.blocks.len();
            let mut def_block = vec![usize::MAX; self.insts.len()];
            for &b in &tree.order {
                for &p in &self.blocks[b].phis {
                    def_block[p as usize] = b;
                }
                for &id in &self.blocks[b].body {
                    def_block[id as usize] = b;
                }
            }
            let _ = &def_block;
            let mut use_sites: Vec<Vec<(usize, Option<u32>)>> = vec![Vec::new(); self.insts.len()];
            for &b in &tree.order {
                for &p in &self.blocks[b].phis {
                    for_each_operand(&self.insts[p as usize].op, |v| {
                        if let V::Inst(u) = v {
                            use_sites[u as usize].push((b, Some(p)));
                        }
                    });
                }
                for &id in &self.blocks[b].body {
                    for_each_operand(&self.insts[id as usize].op, |v| {
                        if let V::Inst(u) = v {
                            use_sites[u as usize].push((b, Some(id)));
                        }
                    });
                }
                if let Some(Term::CondBr(V::Inst(u), _, _)) = self.blocks[b].term {
                    use_sites[u as usize].push((b, None));
                }
            }

            let collect_region = |start: usize,
                                  entry: usize,
                                  join: usize,
                                  blocks: &[Block],
                                  tree: &Tree|
             -> Option<(Vec<usize>, usize)> {
                if start == join {
                    return Some((Vec::new(), entry));
                }
                if start == 0
                    || start == entry
                    || tree.preds[start].len() != 1
                    || tree.preds[start][0] != entry
                    || tree.idom[start] != entry
                {
                    return None;
                }
                let mut reg = Vec::new();
                let mut seen = HashSet::new();
                let mut stack = vec![start];
                seen.insert(start);
                let mut exit: Option<usize> = None;
                while let Some(b) = stack.pop() {
                    if !Self::dominates(&tree.idom, start, b) {
                        return None;
                    }
                    reg.push(b);
                    let term = blocks[b].term?;
                    for &s in successors(Some(term)).iter() {
                        if s == join {
                            if !matches!(term, Term::Br(x) if x == join) {
                                return None;
                            }
                            if let Some(prev) = exit
                                && prev != b
                            {
                                return None;
                            }
                            exit = Some(b);
                        } else if seen.insert(s) {
                            stack.push(s);
                        }
                    }
                }
                let exit = exit?;
                Some((reg, exit))
            };

            let mut touched = vec![false; nb];
            let mut round_changed = false;

            for &entry in &tree.order {
                if touched[entry] {
                    continue;
                }
                let Some(Term::CondBr(c1, t1, f1)) = self.blocks[entry].term else {
                    continue;
                };
                if t1 == f1 {
                    continue;
                }
                let join1_cand = if tree.preds[t1].len() == 2 && tree.preds[t1].contains(&entry) {
                    Some(t1)
                } else if tree.preds[f1].len() == 2 && tree.preds[f1].contains(&entry) {
                    Some(f1)
                } else {
                    let mut cur = t1;
                    let mut steps = 0;
                    let mut found = None;
                    while steps < 16 {
                        steps += 1;
                        match self.blocks[cur].term {
                            Some(Term::Br(next)) => {
                                if tree.preds[next].len() == 2
                                    && Self::dominates(&tree.idom, entry, next)
                                {
                                    found = Some(next);
                                    break;
                                }
                                cur = next;
                            }
                            _ => break,
                        }
                    }
                    found
                };
                let Some(join1) = join1_cand else {
                    continue;
                };
                if join1 == 0
                    || join1 == entry
                    || touched[join1]
                    || tree.preds[join1].len() != 2
                    || !Self::dominates(&tree.idom, entry, join1)
                {
                    continue;
                }
                let Some((reg_t1, pred_t1)) = collect_region(t1, entry, join1, &self.blocks, &tree)
                else {
                    continue;
                };
                let Some((reg_f1, pred_f1)) = collect_region(f1, entry, join1, &self.blocks, &tree)
                else {
                    continue;
                };
                if pred_t1 == pred_f1
                    || !tree.preds[join1].contains(&pred_t1)
                    || !tree.preds[join1].contains(&pred_f1)
                {
                    continue;
                }
                if reg_t1.iter().chain(&reg_f1).any(|&b| touched[b]) {
                    continue;
                }

                let Some(Term::CondBr(c2, raw_t2, raw_f2)) = self.blocks[join1].term else {
                    continue;
                };
                if raw_t2 == raw_f2 {
                    continue;
                }
                let (t2, f2) = if c2 == c1 {
                    (raw_t2, raw_f2)
                } else if self.bool_not(c2) == Some(c1) || self.bool_not(c1) == Some(c2) {
                    (raw_f2, raw_t2)
                } else {
                    continue;
                };

                let join2_cand = if tree.preds[t2].len() == 2 && tree.preds[t2].contains(&join1) {
                    Some(t2)
                } else if tree.preds[f2].len() == 2 && tree.preds[f2].contains(&join1) {
                    Some(f2)
                } else {
                    let mut cur = t2;
                    let mut steps = 0;
                    let mut found = None;
                    while steps < 16 {
                        steps += 1;
                        match self.blocks[cur].term {
                            Some(Term::Br(next)) => {
                                if tree.preds[next].len() == 2
                                    && Self::dominates(&tree.idom, join1, next)
                                {
                                    found = Some(next);
                                    break;
                                }
                                cur = next;
                            }
                            _ => break,
                        }
                    }
                    found
                };
                let Some(join2) = join2_cand else {
                    continue;
                };
                if join2 == 0
                    || join2 == entry
                    || join2 == join1
                    || touched[join2]
                    || tree.preds[join2].len() != 2
                    || !Self::dominates(&tree.idom, join1, join2)
                {
                    continue;
                }
                let Some((reg_t2, pred_t2)) = collect_region(t2, join1, join2, &self.blocks, &tree)
                else {
                    continue;
                };
                let Some((reg_f2, pred_f2)) = collect_region(f2, join1, join2, &self.blocks, &tree)
                else {
                    continue;
                };
                if pred_t2 == pred_f2
                    || !tree.preds[join2].contains(&pred_t2)
                    || !tree.preds[join2].contains(&pred_f2)
                {
                    continue;
                }
                if reg_t2.iter().chain(&reg_f2).any(|&b| {
                    touched[b]
                        || b == entry
                        || b == join1
                        || b == join2
                        || reg_t1.contains(&b)
                        || reg_f1.contains(&b)
                }) {
                    continue;
                }
                if reg_t1.contains(&join2) || reg_f1.contains(&join2) {
                    continue;
                }

                let join1_body_set: HashSet<u32> =
                    self.blocks[join1].body.iter().copied().collect();
                let reg_t2_set: HashSet<usize> = reg_t2.iter().copied().collect();
                let reg_f2_set: HashSet<usize> = reg_f2.iter().copied().collect();
                let join2_phis_set: HashSet<u32> =
                    self.blocks[join2].phis.iter().copied().collect();

                let mut placement: HashMap<u32, u8> = HashMap::new();
                let mut sink_t2: Vec<u32> = Vec::new();
                let mut sink_f2: Vec<u32> = Vec::new();
                let mut sink_j2: Vec<u32> = Vec::new();
                let mut hoist_e: Vec<u32> = Vec::new();
                let mut ok = true;

                for &m in self.blocks[join1].body.iter().rev() {
                    if !self.is_hoistable_pure(&effects, m, false) {
                        ok = false;
                        break;
                    }
                    let mut in_t2 = false;
                    let mut in_f2 = false;
                    let mut in_j2 = false;
                    let mut in_entry = false;
                    let mut bad_use = false;
                    for &(ub, uinst) in &use_sites[m as usize] {
                        if ub == join1 {
                            if let Some(ui) = uinst {
                                if let Some(&pl) = placement.get(&ui) {
                                    match pl {
                                        0 => in_t2 = true,
                                        1 => in_f2 = true,
                                        2 => in_j2 = true,
                                        3 => in_entry = true,
                                        _ => bad_use = true,
                                    }
                                } else {
                                    bad_use = true;
                                }
                            } else {
                                in_entry = true;
                            }
                        } else if reg_t2_set.contains(&ub) {
                            in_t2 = true;
                        } else if reg_f2_set.contains(&ub) {
                            in_f2 = true;
                        } else if ub == join2
                            && uinst.is_some_and(|ui| join2_phis_set.contains(&ui))
                        {
                            let ui = uinst.unwrap();
                            if let Op::Phi(inc) = &self.insts[ui as usize].op {
                                for &(val, from) in inc {
                                    if val == V::Inst(m) {
                                        if from == pred_t2 {
                                            in_t2 = true;
                                        } else if from == pred_f2 {
                                            in_f2 = true;
                                        } else {
                                            bad_use = true;
                                        }
                                    }
                                }
                            } else {
                                bad_use = true;
                            }
                        } else if Self::dominates(&tree.idom, join2, ub) {
                            in_j2 = true;
                        } else {
                            bad_use = true;
                        }
                    }
                    if bad_use {
                        ok = false;
                        break;
                    }
                    let pl = if !in_entry && in_t2 && !in_f2 && !in_j2 && t2 != join2 {
                        0u8
                    } else if !in_entry && in_f2 && !in_t2 && !in_j2 && f2 != join2 {
                        1u8
                    } else if !in_entry && !in_t2 && !in_f2 {
                        2u8
                    } else if in_entry
                        && !in_t2
                        && !in_f2
                        && !in_j2
                        && matches!(self.insts[m as usize].op, Op::Bin(Bin::Xor, _, _))
                    {
                        3u8
                    } else {
                        ok = false;
                        break;
                    };
                    placement.insert(m, pl);
                    match pl {
                        0 => sink_t2.push(m),
                        1 => sink_f2.push(m),
                        2 => sink_j2.push(m),
                        3 => hoist_e.push(m),
                        _ => unreachable!(),
                    }
                }
                if !ok {
                    continue;
                }
                for &m in &self.blocks[join1].body {
                    let pl_m = placement[&m];
                    for_each_operand(&self.insts[m as usize].op, |v| {
                        if let V::Inst(u) = v
                            && join1_body_set.contains(&u)
                        {
                            let pl_u = placement[&u];
                            let legal = pl_u == 3 || pl_u == pl_m;
                            if !legal {
                                ok = false;
                            }
                        }
                    });
                }
                if !ok {
                    continue;
                }

                let mut j1_phi_map: HashMap<u32, (V, V)> = HashMap::new();
                for &p in &self.blocks[join1].phis {
                    let Op::Phi(inc) = &self.insts[p as usize].op else {
                        ok = false;
                        break;
                    };
                    let vt = inc
                        .iter()
                        .rfind(|&&(_, from)| from == pred_t1)
                        .map(|&(v, _)| v);
                    let vf = inc
                        .iter()
                        .rfind(|&&(_, from)| from == pred_f1)
                        .map(|&(v, _)| v);
                    let (Some(vt), Some(vf)) = (vt, vf) else {
                        ok = false;
                        break;
                    };
                    j1_phi_map.insert(p, (vt, vf));
                }
                if !ok {
                    continue;
                }

                hoist_e.reverse();
                sink_t2.reverse();
                sink_f2.reverse();
                sink_j2.reverse();

                self.blocks[entry].body.extend(hoist_e);
                if !sink_t2.is_empty() {
                    let old = std::mem::take(&mut self.blocks[t2].body);
                    sink_t2.extend(old);
                    self.blocks[t2].body = sink_t2;
                }
                if !sink_f2.is_empty() {
                    let old = std::mem::take(&mut self.blocks[f2].body);
                    sink_f2.extend(old);
                    self.blocks[f2].body = sink_f2;
                }
                if !sink_j2.is_empty() {
                    let old = std::mem::take(&mut self.blocks[join2].body);
                    sink_j2.extend(old);
                    self.blocks[join2].body = sink_j2;
                }

                if !j1_phi_map.is_empty() {
                    for &b in &reg_t2 {
                        for &id in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                            map_operands(&mut self.insts[id as usize].op, |v| {
                                if let V::Inst(u) = v
                                    && let Some(&(vt, _)) = j1_phi_map.get(&u)
                                {
                                    vt
                                } else {
                                    v
                                }
                            });
                        }
                        if let Some(Term::CondBr(V::Inst(u), bt, bf)) = self.blocks[b].term
                            && let Some(&(vt, _)) = j1_phi_map.get(&u)
                        {
                            self.blocks[b].term = Some(Term::CondBr(vt, bt, bf));
                        }
                    }
                    for &b in &reg_f2 {
                        for &id in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                            map_operands(&mut self.insts[id as usize].op, |v| {
                                if let V::Inst(u) = v
                                    && let Some(&(_, vf)) = j1_phi_map.get(&u)
                                {
                                    vf
                                } else {
                                    v
                                }
                            });
                        }
                        if let Some(Term::CondBr(V::Inst(u), bt, bf)) = self.blocks[b].term
                            && let Some(&(_, vf)) = j1_phi_map.get(&u)
                        {
                            self.blocks[b].term = Some(Term::CondBr(vf, bt, bf));
                        }
                    }
                }

                let new_true_entry_target = if t1 != join1 {
                    t1
                } else if t2 != join2 {
                    t2
                } else {
                    join2
                };
                let new_false_entry_target = if f1 != join1 {
                    f1
                } else if f2 != join2 {
                    f2
                } else {
                    join2
                };
                self.blocks[entry].term = Some(Term::CondBr(
                    c1,
                    new_true_entry_target,
                    new_false_entry_target,
                ));

                if t1 != join1 {
                    self.blocks[pred_t1].term =
                        Some(Term::Br(if t2 != join2 { t2 } else { join2 }));
                }
                if f1 != join1 {
                    self.blocks[pred_f1].term =
                        Some(Term::Br(if f2 != join2 { f2 } else { join2 }));
                }
                if t2 != join2 {
                    let new_t2_pred = pred_t1;
                    for &p in &self.blocks[t2].phis {
                        if let Op::Phi(inc) = &mut self.insts[p as usize].op {
                            for entry_inc in inc.iter_mut() {
                                if entry_inc.1 == join1 {
                                    entry_inc.1 = new_t2_pred;
                                }
                            }
                        }
                    }
                }
                if f2 != join2 {
                    let new_f2_pred = pred_f1;
                    for &p in &self.blocks[f2].phis {
                        if let Op::Phi(inc) = &mut self.insts[p as usize].op {
                            for entry_inc in inc.iter_mut() {
                                if entry_inc.1 == join1 {
                                    entry_inc.1 = new_f2_pred;
                                }
                            }
                        }
                    }
                }

                let new_pred_t = if t2 != join2 { pred_t2 } else { pred_t1 };
                let new_pred_f = if f2 != join2 { pred_f2 } else { pred_f1 };
                for &q in &self.blocks[join2].phis {
                    if let Op::Phi(inc) = &mut self.insts[q as usize].op {
                        for (val, from) in inc.iter_mut() {
                            if *from == pred_t2 {
                                if let V::Inst(u) = *val
                                    && let Some(&(vt, _)) = j1_phi_map.get(&u)
                                {
                                    *val = vt;
                                }
                                *from = new_pred_t;
                            } else if *from == pred_f2 {
                                if let V::Inst(u) = *val
                                    && let Some(&(_, vf)) = j1_phi_map.get(&u)
                                {
                                    *val = vf;
                                }
                                *from = new_pred_f;
                            }
                        }
                    }
                }
                let old_j1_phis = std::mem::take(&mut self.blocks[join1].phis);
                for p in old_j1_phis {
                    let (vt, vf) = j1_phi_map[&p];
                    self.insts[p as usize].op = Op::Phi(vec![(vt, new_pred_t), (vf, new_pred_f)]);
                    self.blocks[join2].phis.push(p);
                }

                self.blocks[join1].body.clear();
                self.blocks[join1].term = None;
                touched[entry] = true;
                touched[join1] = true;
                touched[join2] = true;
                for &b in reg_t1.iter().chain(&reg_f1).chain(&reg_t2).chain(&reg_f2) {
                    touched[b] = true;
                }
                round_changed = true;
                any_changed = true;
            }
            if !round_changed {
                break;
            }
        }
        any_changed
    }

    /// Folds small two-arm diamonds whose memory ops were hoisted out by
    /// `place_descriptors` (such as `in_heap` view-shift diamonds leaving
    /// only `extractvalue` or `slt(entry, 0)` joins) into branchless `select`s
    /// (OceanDrive 73a5cfdb78).
    pub(super) fn fold_simple_diamonds(&mut self) {
        for _ in 0..8 {
            if self.blocks.len() < 3 {
                break;
            }
            let reached = self.reached();
            let mut incoming_edges = vec![0usize; self.blocks.len()];
            for (b, block) in self.blocks.iter().enumerate() {
                if !reached[b] {
                    continue;
                }
                for &to in successors(block.term).iter() {
                    incoming_edges[to] += 1;
                }
            }
            let mut touched = vec![false; self.blocks.len()];
            let mut repl = vec![None; self.insts.len()];
            let mut changed = false;

            for entry in 0..self.blocks.len() {
                if !reached[entry] || touched[entry] {
                    continue;
                }
                let Some(Term::CondBr(cond, t, f)) = self.blocks[entry].term else {
                    continue;
                };
                if t == f {
                    continue;
                }
                let is_arm = |b: usize, m: usize, incoming: &[usize], touched: &[bool]| {
                    b != 0
                        && b != entry
                        && b != m
                        && !touched[b]
                        && incoming[b] == 1
                        && self.blocks[b].phis.is_empty()
                        && matches!(self.blocks[b].term, Some(Term::Br(x)) if x == m)
                };

                let Some(Term::Br(m)) = self.blocks[t].term else {
                    continue;
                };
                if m == 0
                    || m == entry
                    || touched[m]
                    || !is_arm(t, m, &incoming_edges, &touched)
                    || !is_arm(f, m, &incoming_edges, &touched)
                {
                    continue;
                }

                let pure_inst = |i: u32| {
                    matches!(
                        &self.insts[i as usize].op,
                        Op::Extract(..) | Op::Cast(..) | Op::Cmp(..) | Op::Select(..)
                    ) || matches!(
                        &self.insts[i as usize].op,
                        Op::Bin(op, ..)
                            if !matches!(op, Bin::SDiv | Bin::UDiv | Bin::URem)
                    )
                };
                let tb = &self.blocks[t].body;
                let fb = &self.blocks[f].body;
                if tb.len() + fb.len() > 4
                    || !tb.iter().all(|&i| pure_inst(i))
                    || !fb.iter().all(|&i| pure_inst(i))
                {
                    continue;
                }
                let has_extract = tb
                    .iter()
                    .chain(fb.iter())
                    .any(|&i| matches!(self.insts[i as usize].op, Op::Extract(..)));
                let is_in_heap_cmp = matches!(
                    self.op_of(cond),
                    Some(&Op::Cmp(pred::SLT, _, zero)) if self.int_k(zero) == Some((32, 0))
                );
                if !has_extract && !is_in_heap_cmp {
                    continue;
                }

                let mut phi_pairs = Vec::with_capacity(self.blocks[m].phis.len());
                let mut phis_ok = true;
                for &p in &self.blocks[m].phis {
                    let Op::Phi(incoming) = &self.insts[p as usize].op else {
                        phis_ok = false;
                        break;
                    };
                    let vt = incoming
                        .iter()
                        .rfind(|&&(_, from)| from == t)
                        .map(|&(v, _)| v);
                    let vf = incoming
                        .iter()
                        .rfind(|&&(_, from)| from == f)
                        .map(|&(v, _)| v);
                    let (Some(vt), Some(vf)) = (vt, vf) else {
                        phis_ok = false;
                        break;
                    };
                    let ty = self.insts[p as usize].ty;
                    let select_legal = matches!(
                        self.types[ty.0 as usize],
                        TypeDef::Int(_) | TypeDef::Float | TypeDef::Double
                    );
                    if vt != vf && !select_legal {
                        phis_ok = false;
                        break;
                    }
                    phi_pairs.push((p, vt, vf));
                }
                if !phis_ok {
                    continue;
                }

                let arm_t = std::mem::take(&mut self.blocks[t]);
                self.blocks[entry].body.extend(arm_t.body);
                let arm_f = std::mem::take(&mut self.blocks[f]);
                self.blocks[entry].body.extend(arm_f.body);
                touched[t] = true;
                touched[f] = true;

                let mut remaining_phis = Vec::new();
                for (p, vt, vf) in phi_pairs {
                    let sel = if vt == vf {
                        vt
                    } else {
                        self.select(entry, cond, vt, vf)
                    };
                    let Op::Phi(incoming) = &mut self.insts[p as usize].op else {
                        unreachable!()
                    };
                    incoming.retain(|&(_, from)| reached[from] && from != t && from != f);
                    if incoming.is_empty() {
                        repl[p as usize] = Some(sel);
                    } else {
                        incoming.push((sel, entry));
                        remaining_phis.push(p);
                    }
                }
                self.blocks[m].phis = remaining_phis;
                self.blocks[entry].term = Some(Term::Br(m));
                incoming_edges[m] = incoming_edges[m].saturating_sub(1);
                touched[entry] = true;
                touched[m] = true;
                changed = true;
            }

            if !changed {
                break;
            }
            if repl.iter().any(Option::is_some) {
                repl.resize(self.insts.len(), None);
                self.rewrite_values(&repl);
            }
        }
    }

    /// A block reached solely by an unconditional branch can continue in
    /// its predecessor. Calls stay in order and every outgoing phi still
    /// gets the same value on the renamed edge.
    pub(super) fn merge_linear_blocks(&mut self) {
        if self.blocks.len() < 2 {
            return;
        }
        let reached = self.reached();
        let mut incoming_edges = vec![0; self.blocks.len()];
        for block in &self.blocks {
            for &to in successors(block.term).iter() {
                incoming_edges[to] += 1;
            }
        }
        let mut repl = vec![None; self.insts.len()];
        for b in (0..self.blocks.len()).filter(|&b| reached[b]) {
            while let Some(Term::Br(to)) = self.blocks[b].term {
                if to == 0 || to == b || incoming_edges[to] != 1 {
                    break;
                }
                let next = std::mem::take(&mut self.blocks[to]);
                for i in next.phis {
                    let Op::Phi(incoming) = &self.insts[i as usize].op else {
                        unreachable!()
                    };
                    let &[(value, from)] = incoming.as_slice() else {
                        unreachable!("one incoming edge")
                    };
                    debug_assert_eq!(from, b);
                    repl[i as usize] = Some(value);
                }
                self.blocks[b].body.extend(next.body);
                self.blocks[b].term = next.term;
                for &succ in successors(next.term).iter() {
                    for &i in &self.blocks[succ].phis {
                        let Op::Phi(incoming) = &mut self.insts[i as usize].op else {
                            unreachable!()
                        };
                        for (_, from) in incoming {
                            if *from == to {
                                *from = b;
                            }
                        }
                    }
                }
            }
        }
        if repl.iter().any(Option::is_some) {
            self.rewrite_values(&repl);
        }
    }

    /// Simplifies the CFG in place by folding identical-target conditional
    /// branches (`CondBr(_, t, t)` -> `Br(t)`), threading empty phi-free
    /// trampolines into phi-free targets, and coalescing single-predecessor
    /// unconditional chains (`a: Br(b)` into `a`) (`larpcity/larp#3758`).
    pub(super) fn simplify_cfg(&mut self, reached: Option<Vec<bool>>) -> bool {
        let n = self.blocks.len();
        if n <= 1 {
            return false;
        }
        let mut reached = reached.unwrap_or_else(|| self.reached());
        let mut pred_count = vec![0usize; n];
        for b in 0..n {
            if !reached[b] {
                continue;
            }
            for &s in successors(self.blocks[b].term).iter() {
                pred_count[s] += 1;
            }
        }
        let resolve_opt =
            |repl: &[Option<V>], v: V| -> V { if repl.is_empty() { v } else { resolve(repl, v) } };
        let mut repl: Vec<Option<V>> = Vec::new();
        let mut phi_marks = vec![0u32; self.insts.len()];
        let mut phi_gen = 0u32;
        let mut any_changed = false;
        let mut any_phi_replaced = false;

        loop {
            let mut round = false;

            // 1. Fold `CondBr(_, t, t)` -> `Br(t)` when every phi in `t`
            // agrees on a single incoming value for `b`.
            for b in 0..n {
                if !reached[b] {
                    continue;
                }
                let Some(Term::CondBr(_, t, f)) = self.blocks[b].term else {
                    continue;
                };
                if t != f {
                    continue;
                }
                let mut can_fold = true;
                for &p in &self.blocks[t].phis {
                    let Op::Phi(incoming) = &self.insts[p as usize].op else {
                        can_fold = false;
                        break;
                    };
                    let mut vals = incoming
                        .iter()
                        .filter(|&&(_, from)| from == b)
                        .map(|&(v, _)| resolve_opt(&repl, v));
                    if let Some(first) = vals.next()
                        && !vals.all(|v| v == first)
                    {
                        can_fold = false;
                        break;
                    }
                }
                if !can_fold {
                    continue;
                }
                for &p in &self.blocks[t].phis {
                    if let Op::Phi(incoming) = &mut self.insts[p as usize].op {
                        let mut kept_one = false;
                        incoming.retain(|&(_, from)| {
                            if from == b {
                                if kept_one {
                                    return false;
                                }
                                kept_one = true;
                            }
                            true
                        });
                    }
                }
                self.blocks[b].term = Some(Term::Br(t));
                pred_count[t] -= 1;
                round = true;
                any_changed = true;
            }

            // 2. Coalesce single-predecessor unconditional fallthrough `a -> b`.
            for a in 0..n {
                if !reached[a] {
                    continue;
                }
                while let Some(Term::Br(b)) = self.blocks[a].term {
                    if b == 0 || b == a || pred_count[b] != 1 {
                        break;
                    }
                    let mut phi_vals: Vec<(u32, V)> = Vec::new();
                    let mut ok = true;
                    if !self.blocks[b].phis.is_empty() {
                        phi_gen += 1;
                        for &pid in &self.blocks[b].phis {
                            phi_marks[pid as usize] = phi_gen;
                        }
                    }
                    for &p in &self.blocks[b].phis {
                        let Op::Phi(incoming) = &self.insts[p as usize].op else {
                            ok = false;
                            break;
                        };
                        let mut from_a = incoming
                            .iter()
                            .filter(|&&(_, from)| from == a)
                            .map(|&(v, _)| resolve_opt(&repl, v));
                        let Some(first) = from_a.next() else {
                            ok = false;
                            break;
                        };
                        if !from_a.all(|v| v == first) {
                            ok = false;
                            break;
                        }
                        if let V::Inst(id) = first
                            && phi_marks[id as usize] == phi_gen
                        {
                            ok = false;
                            break;
                        }
                        phi_vals.push((p, first));
                    }
                    if !ok {
                        break;
                    }
                    if !phi_vals.is_empty() && repl.is_empty() {
                        repl.resize(self.insts.len(), None);
                    }
                    for (p, v) in phi_vals {
                        repl[p as usize] = Some(v);
                        any_phi_replaced = true;
                    }
                    let b_body = std::mem::take(&mut self.blocks[b].body);
                    let b_term = self.blocks[b].term.take();
                    self.blocks[b].phis.clear();
                    self.blocks[a].body.extend(b_body);
                    self.blocks[a].term = b_term;
                    reached[b] = false;
                    pred_count[b] = 0;

                    let succs = successors(b_term);
                    for (idx, &s) in succs.iter().enumerate() {
                        if succs[..idx].contains(&s) {
                            continue;
                        }
                        for &q in &self.blocks[s].phis {
                            if let Op::Phi(incoming) = &mut self.insts[q as usize].op {
                                for (_, from) in incoming.iter_mut() {
                                    if *from == b {
                                        *from = a;
                                    }
                                }
                            }
                        }
                    }
                    round = true;
                    any_changed = true;
                }
            }

            // 3. Thread jumps through empty phi-free trampolines.
            let mut thread_next = vec![None; n];
            for e in 1..n {
                if reached[e]
                    && self.blocks[e].phis.is_empty()
                    && self.blocks[e].body.is_empty()
                    && let Some(Term::Br(t)) = self.blocks[e].term
                    && t != 0
                    && t != e
                    && self.blocks[t].phis.is_empty()
                {
                    thread_next[e] = Some(t);
                }
            }
            let mut state = vec![0u8; n];
            state[0] = 2;
            let mut dest: Vec<usize> = (0..n).collect();
            let mut stack: Vec<usize> = Vec::new();
            for start in 1..n {
                if state[start] != 0 || thread_next[start].is_none() {
                    state[start] = 2;
                    continue;
                }
                stack.clear();
                let mut cur = start;
                let final_dest = loop {
                    if state[cur] == 2 {
                        break dest[cur];
                    }
                    if state[cur] == 1 {
                        let cyc_start = stack
                            .iter()
                            .position(|&b| b == cur)
                            .expect("cycle node on stack");
                        let rep = stack[cyc_start..]
                            .iter()
                            .copied()
                            .min_by_key(|&b| (pred_count[b] <= 1, b))
                            .expect("non-empty cycle");
                        if let Some(old_next) = thread_next[rep].take() {
                            self.blocks[rep].term = Some(Term::Br(rep));
                            pred_count[old_next] -= 1;
                            pred_count[rep] += 1;
                            round = true;
                            any_changed = true;
                        }
                        break rep;
                    }
                    if let Some(nxt) = thread_next[cur] {
                        state[cur] = 1;
                        stack.push(cur);
                        cur = nxt;
                    } else {
                        state[cur] = 2;
                        dest[cur] = cur;
                        break cur;
                    }
                };
                for b in stack.drain(..) {
                    state[b] = 2;
                    dest[b] = final_dest;
                }
            }

            let can_single_thread = |arm: usize, target: usize, pred_count: &[usize]| -> bool {
                if arm == target || !reached[target] || pred_count[target] != 1 {
                    return false;
                }
                let mut cur = arm;
                let mut steps = 0usize;
                while cur != target {
                    if pred_count[cur] != 1 || steps >= n {
                        return false;
                    }
                    let Some(nxt) = thread_next[cur] else {
                        return false;
                    };
                    cur = nxt;
                    steps += 1;
                }
                true
            };

            for p in 0..n {
                if !reached[p] || thread_next[p].is_some() {
                    continue;
                }
                match self.blocks[p].term {
                    Some(Term::Br(dst)) => {
                        let ta = dest[dst];
                        if ta != dst {
                            self.blocks[p].term = Some(Term::Br(ta));
                            pred_count[dst] -= 1;
                            pred_count[ta] += 1;
                            round = true;
                            any_changed = true;
                        }
                    }
                    Some(Term::CondBr(c, a, b)) => {
                        let (ta, tb) = (dest[a], dest[b]);
                        if ta == tb && self.blocks[ta].phis.is_empty() {
                            self.blocks[p].term = Some(Term::Br(ta));
                            pred_count[a] -= 1;
                            pred_count[b] -= 1;
                            pred_count[ta] += 1;
                            round = true;
                            any_changed = true;
                        } else if ta != tb {
                            let mut na = a;
                            let mut nb = b;
                            let mut term_changed = false;
                            if a != ta && can_single_thread(a, ta, &pred_count) {
                                na = ta;
                                pred_count[a] -= 1;
                                pred_count[ta] += 1;
                                term_changed = true;
                            }
                            if b != tb && can_single_thread(b, tb, &pred_count) {
                                nb = tb;
                                pred_count[b] -= 1;
                                pred_count[tb] += 1;
                                term_changed = true;
                            }
                            if term_changed {
                                self.blocks[p].term = Some(Term::CondBr(c, na, nb));
                                round = true;
                                any_changed = true;
                            }
                        }
                    }
                    _ => {}
                }
            }

            let reap_dead_trampolines =
                |blocks: &mut [Block],
                 reached: &mut [bool],
                 pred_count: &mut [usize],
                 thread_next: &[Option<usize>],
                 round: &mut bool,
                 any_changed: &mut bool| {
                    let mut dead_q = Vec::new();
                    for e in 1..n {
                        if reached[e] && pred_count[e] == 0 && thread_next[e].is_some() {
                            dead_q.push(e);
                        }
                    }
                    let mut qi = 0;
                    while qi < dead_q.len() {
                        let e = dead_q[qi];
                        qi += 1;
                        if !reached[e] {
                            continue;
                        }
                        if let Some(Term::Br(nxt)) = blocks[e].term {
                            reached[e] = false;
                            blocks[e].term = None;
                            pred_count[nxt] -= 1;
                            if reached[nxt] && pred_count[nxt] == 0 && thread_next[nxt].is_some() {
                                dead_q.push(nxt);
                            }
                            *round = true;
                            *any_changed = true;
                        }
                    }
                };

            reap_dead_trampolines(
                &mut self.blocks,
                &mut reached,
                &mut pred_count,
                &thread_next,
                &mut round,
                &mut any_changed,
            );

            for e in 1..n {
                if !reached[e] || thread_next[e].is_none() {
                    continue;
                }
                if let Some(Term::Br(dst)) = self.blocks[e].term {
                    let ta = dest[dst];
                    if ta != dst {
                        self.blocks[e].term = Some(Term::Br(ta));
                        pred_count[dst] -= 1;
                        pred_count[ta] += 1;
                        round = true;
                        any_changed = true;
                    }
                }
            }

            reap_dead_trampolines(
                &mut self.blocks,
                &mut reached,
                &mut pred_count,
                &thread_next,
                &mut round,
                &mut any_changed,
            );

            if !round {
                break;
            }
        }

        if any_phi_replaced {
            for b in 0..n {
                if !reached[b] {
                    continue;
                }
                if let Some(Term::CondBr(c, t, f)) = self.blocks[b].term {
                    self.blocks[b].term = Some(Term::CondBr(resolve(&repl, c), t, f));
                }
            }
            let (blocks, insts) = (&self.blocks, &mut self.insts);
            for (b, blk) in blocks.iter().enumerate() {
                if !reached[b] {
                    continue;
                }
                for &i in blk.phis.iter().chain(&blk.body) {
                    map_operands(&mut insts[i as usize].op, |v| resolve(&repl, v));
                }
            }
        }

        any_changed
    }

    pub(super) fn fold_exec_masks(&mut self) -> bool {
        let tree = self.dominator_tree();
        let mut repl = vec![None; self.insts.len()];
        let mut changed = false;
        let mut uses = vec![0usize; self.insts.len()];
        for block in &self.blocks {
            for &id in block.phis.iter().chain(&block.body) {
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(i) = v {
                        uses[i as usize] += 1;
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(i), ..)) = block.term {
                uses[i as usize] += 1;
            }
        }
        let yes_value = self.bool(true);
        let no_value = self.bool(false);
        for &b in &tree.order {
            let mut votes = HashMap::new();
            let mut edge = None;
            let mut vote_edge = None;
            if let &[parent] = tree.preds[b].as_slice()
                && let Some(Term::CondBr(cond, yes, no)) = self.blocks[parent].term
                && yes != no
            {
                let value = self.bool(b == yes);
                votes.insert(cond, value);
                edge = Some((cond, b == yes));
                if let Some([_, predicate]) = self.call_args(cond, "dx.op.waveAnyTrue") {
                    vote_edge = Some((*predicate, b == yes));
                    votes.insert(*predicate, value);
                }
            }
            let mut previous = None;
            for &id in &self.blocks[b].body {
                let v = V::Inst(id);
                if let Some(&[_, predicate]) = self.call_args(v, "dx.op.waveAnyTrue") {
                    let mut implied = None;
                    if !votes.contains_key(&predicate) {
                        if let Some((test, holds)) = edge {
                            implied = self.guard_implies(test, holds, predicate, 4);
                        }
                        if implied.is_none()
                            && let Some((mask, any)) = vote_edge
                        {
                            implied = if any {
                                self.guard_implies(mask, true, predicate, 4).filter(|&v| v)
                            } else {
                                self.guard_implies(mask, false, predicate, 4)
                            };
                        }
                    }
                    let first = *votes.entry(predicate).or_insert(match implied {
                        Some(true) => yes_value,
                        Some(false) => no_value,
                        None => v,
                    });
                    if first != v {
                        repl[id as usize] = Some(first);
                        changed = true;
                    }
                }
                if let Op::Select(c, t, f) = self.insts[id as usize].op {
                    let mut arms = [t, f];
                    for (side, arm) in arms.iter_mut().enumerate() {
                        if Some(*arm) == previous
                            && matches!(*arm, V::Inst(i) if uses[i as usize] == 1)
                            && let Some(&Op::Select(inner, a, b)) = self.op_of(*arm)
                            && inner == c
                        {
                            *arm = [a, b][side];
                            changed = true;
                        }
                    }
                    self.insts[id as usize].op = Op::Select(c, arms[0], arms[1]);
                }
                previous = Some(v);
            }
        }
        if changed {
            self.rewrite_values(&repl);
        }
        changed
    }

    /// Collapses nested `select` chains and factors common outer `select`/`and`/`or`
    /// operations out of `select` arms so duplicated per-lane guard trees shrink
    /// exponentially and expose CSE opportunities in `merge()`.
    pub(super) fn simplify_select_trees(&mut self) -> bool {
        let rule_zero = !shadow_cs_relief();
        let mut any_changed = false;
        let i1_ty = self.int(1);
        for _ in 0..4 {
            let reached = self.reached();
            let mut uses = vec![0u32; self.insts.len()];
            for (b, blk) in self.blocks.iter().enumerate() {
                if !reached[b] {
                    continue;
                }
                for &id in blk.phis.iter().chain(&blk.body) {
                    for_each_operand(&self.insts[id as usize].op, |v| {
                        if let V::Inst(u) = v {
                            uses[u as usize] += 1;
                        }
                    });
                }
                if let Some(Term::CondBr(V::Inst(u), _, _)) = blk.term {
                    uses[u as usize] += 1;
                }
            }
            let mut round_changed = false;
            let num_blocks = self.blocks.len();
            for b in 0..num_blocks {
                if !reached[b] || self.blocks[b].body.is_empty() {
                    continue;
                }
                let old_body = std::mem::take(&mut self.blocks[b].body);
                let mut new_body = Vec::with_capacity(old_body.len());
                for i in old_body {
                    let ty = self.insts[i as usize].ty;
                    if let Op::Select(c, t, f) = self.insts[i as usize].op {
                        if rule_zero
                            && self.int_bits(ty) == Some(1)
                            && self.int_bits(self.type_of(c)) == Some(1)
                        {
                            if self.int_k(f) == Some((1, 1))
                                && let Some(a) = self.bool_not(t)
                            {
                                let k_true = self.bool(true);
                                let m_id = self.insts.len() as u32;
                                self.insts.push(Inst {
                                    ty: i1_ty,
                                    op: Op::Bin(Bin::And, c, a),
                                });
                                uses.push(1);
                                self.insts[i as usize].op =
                                    Op::Bin(Bin::Xor, V::Inst(m_id), k_true);
                                new_body.push(m_id);
                                new_body.push(i);
                                round_changed = true;
                                continue;
                            }
                            if self.int_k(t) == Some((1, 0))
                                && let Some(a) = self.bool_not(f)
                            {
                                let k_true = self.bool(true);
                                let m_id = self.insts.len() as u32;
                                self.insts.push(Inst {
                                    ty: i1_ty,
                                    op: Op::Bin(Bin::Or, c, a),
                                });
                                uses.push(1);
                                self.insts[i as usize].op =
                                    Op::Bin(Bin::Xor, V::Inst(m_id), k_true);
                                new_body.push(m_id);
                                new_body.push(i);
                                round_changed = true;
                                continue;
                            }
                        }
                        // 1. `select(c1, select(c2, a, b), b)` -> `select(c1 & c2, a, b)`
                        if let V::Inst(ti) = t
                            && uses[ti as usize] == 1
                            && let Op::Select(c2, a, b_arm) = self.insts[ti as usize].op
                            && b_arm == f
                        {
                            let m_id = self.insts.len() as u32;
                            self.insts.push(Inst {
                                ty: i1_ty,
                                op: Op::Bin(Bin::And, c, c2),
                            });
                            uses.push(1);
                            uses[ti as usize] = 0;
                            self.insts[i as usize].op = Op::Select(V::Inst(m_id), a, f);
                            new_body.push(m_id);
                            new_body.push(i);
                            round_changed = true;
                            continue;
                        }
                        // 2. `select(c1, a, select(c2, a, b))` -> `select(c1 | c2, a, b)`
                        if let V::Inst(fi) = f
                            && uses[fi as usize] == 1
                            && let Op::Select(c2, a, b_arm) = self.insts[fi as usize].op
                            && a == t
                        {
                            let m_id = self.insts.len() as u32;
                            self.insts.push(Inst {
                                ty: i1_ty,
                                op: Op::Bin(Bin::Or, c, c2),
                            });
                            uses.push(1);
                            uses[fi as usize] = 0;
                            self.insts[i as usize].op = Op::Select(V::Inst(m_id), t, b_arm);
                            new_body.push(m_id);
                            new_body.push(i);
                            round_changed = true;
                            continue;
                        }
                        // 3. `select(c1, or(c2, x), x)` (i1) -> `or(c1 & c2, x)`
                        if ty == i1_ty
                            && let V::Inst(ti) = t
                            && uses[ti as usize] == 1
                            && let Op::Bin(Bin::Or, oa, ob) = self.insts[ti as usize].op
                            && (oa == f || ob == f)
                        {
                            let c2 = if oa == f { ob } else { oa };
                            let m_id = self.insts.len() as u32;
                            self.insts.push(Inst {
                                ty: i1_ty,
                                op: Op::Bin(Bin::And, c, c2),
                            });
                            uses.push(1);
                            uses[ti as usize] = 0;
                            self.insts[i as usize].op = Op::Bin(Bin::Or, V::Inst(m_id), f);
                            new_body.push(m_id);
                            new_body.push(i);
                            round_changed = true;
                            continue;
                        }
                        // 4. Factor identical outer select/and/or out of both arms when at least
                        //    one arm is single-use (net instruction count <= 0 and exposes CSE):
                        //    `select(c, op(k, a), op(k, b))` -> `op(k, select(c, a, b))`
                        if let (V::Inst(ti), V::Inst(fi)) = (t, f)
                            && ti != fi
                            && (uses[ti as usize] == 1 || uses[fi as usize] == 1)
                        {
                            let factored = match (
                                self.insts[ti as usize].op.clone(),
                                self.insts[fi as usize].op.clone(),
                            ) {
                                (Op::Select(d1, a1, b1), Op::Select(d2, a2, b2)) if d1 == d2 => {
                                    if a1 == a2 {
                                        Some((Op::Select(c, b1, b2), true, d1, a1))
                                    } else if b1 == b2 {
                                        Some((Op::Select(c, a1, a2), false, d1, b1))
                                    } else {
                                        None
                                    }
                                }
                                _ => None,
                            };
                            if let Some((inner_op, shared_true, d1, k)) = factored {
                                let s_id = self.insts.len() as u32;
                                self.insts.push(Inst { ty, op: inner_op });
                                uses.push(1);
                                uses[ti as usize] = uses[ti as usize].saturating_sub(1);
                                uses[fi as usize] = uses[fi as usize].saturating_sub(1);
                                self.insts[i as usize].op = if shared_true {
                                    Op::Select(d1, k, V::Inst(s_id))
                                } else {
                                    Op::Select(d1, V::Inst(s_id), k)
                                };
                                new_body.push(s_id);
                                new_body.push(i);
                                round_changed = true;
                                continue;
                            }
                            if self.int_bits(ty).is_some()
                                && let (Op::Bin(bop1, a1, b1), Op::Bin(bop2, a2, b2)) = (
                                    self.insts[ti as usize].op.clone(),
                                    self.insts[fi as usize].op.clone(),
                                )
                                && bop1 == bop2
                                && matches!(bop1, Bin::And | Bin::Or)
                            {
                                let shared = if a1 == a2 {
                                    Some((a1, b1, b2))
                                } else if a1 == b2 {
                                    Some((a1, b1, a2))
                                } else if b1 == a2 {
                                    Some((b1, a1, b2))
                                } else if b1 == b2 {
                                    Some((b1, a1, a2))
                                } else {
                                    None
                                };
                                if let Some((k, o1, o2)) = shared {
                                    let s_id = self.insts.len() as u32;
                                    self.insts.push(Inst {
                                        ty,
                                        op: Op::Select(c, o1, o2),
                                    });
                                    uses.push(1);
                                    uses[ti as usize] = uses[ti as usize].saturating_sub(1);
                                    uses[fi as usize] = uses[fi as usize].saturating_sub(1);
                                    self.insts[i as usize].op = Op::Bin(bop1, k, V::Inst(s_id));
                                    new_body.push(s_id);
                                    new_body.push(i);
                                    round_changed = true;
                                    continue;
                                }
                            }
                        }
                    }
                    new_body.push(i);
                }
                self.blocks[b].body = new_body;
            }
            if !round_changed {
                break;
            }
            any_changed = true;
        }
        any_changed
    }

    /// Arkenoz #1065 identified costly legacy zero guards in deferred shaders.
    /// When unpacking an integer channel, the conversion can only yield +0
    /// or a normal number. At zero, scaling by a positive normal constant
    /// already gives exactly +0. This proof is local to the two operands.
    pub(super) fn fold_scaled_integer_guards(&mut self) {
        let mut replacements = None;
        for block in &self.blocks {
            for &id in &block.body {
                let Op::Select(V::Inst(test), zero, V::Inst(product)) = self.insts[id as usize].op
                else {
                    continue;
                };
                if self.f32_value(zero).map(f32::to_bits) != Some(0) {
                    continue;
                }
                let Op::Cmp(pred::OEQ, lhs, rhs) = self.insts[test as usize].op else {
                    continue;
                };
                let x = if rhs == zero {
                    lhs
                } else if lhs == zero {
                    rhs
                } else {
                    continue;
                };
                let V::Inst(convert) = x else { continue };
                if !matches!(
                    self.insts[convert as usize].op,
                    Op::Cast(Cast::UiToFp | Cast::SiToFp, _)
                ) {
                    continue;
                }
                let Op::Bin(Bin::Mul, a, b) = self.insts[product as usize].op else {
                    continue;
                };
                let scale = if a == x {
                    b
                } else if b == x {
                    a
                } else {
                    continue;
                };
                if self
                    .float_k(scale)
                    .is_some_and(|k| k > 0.0 && k.is_normal())
                {
                    let repl = replacements.get_or_insert_with(|| vec![None; self.insts.len()]);
                    repl[id as usize] = Some(V::Inst(product));
                }
            }
        }
        if let Some(repl) = replacements {
            self.rewrite_values(&repl);
        }
    }

    pub(super) fn narrow_guarded_selects(&mut self) -> bool {
        let reached = self.reached();
        let mut uses = vec![0u32; self.insts.len()];
        for (b, blk) in self.blocks.iter().enumerate() {
            if !reached[b] {
                continue;
            }
            for &id in blk.phis.iter().chain(&blk.body) {
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(u) = v {
                        uses[u as usize] += 1;
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(u), _, _)) = blk.term {
                uses[u as usize] += 1;
            }
        }
        let is_safe_passthrough = |id: u32, insts: &[Inst], funcs: &[Func]| -> bool {
            let eff = match &insts[id as usize].op {
                Op::Call(f, _) => effect(&funcs[*f as usize]),
                _ => Effect::Pure,
            };
            if eff != Effect::Pure {
                return false;
            }
            matches!(
                insts[id as usize].op,
                Op::Bin(b, ..) if !matches!(b, Bin::SDiv | Bin::UDiv | Bin::URem)
            ) || matches!(
                insts[id as usize].op,
                Op::Cast(..) | Op::Cmp(..) | Op::Extract(..) | Op::Select(..)
            )
        };
        let mut dead_q = Vec::new();
        let drop_dead_uses =
            |dead_q: &mut Vec<u32>, uses: &mut [u32], insts: &[Inst], funcs: &[Func]| {
                while let Some(d) = dead_q.pop() {
                    let is_pure = match &insts[d as usize].op {
                        Op::Call(f, _) => effect(&funcs[*f as usize]) == Effect::Pure,
                        Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) => false,
                        _ => true,
                    };
                    if !is_pure {
                        continue;
                    }
                    for_each_operand(&insts[d as usize].op, |v| {
                        if let V::Inst(op) = v
                            && uses[op as usize] > 0
                        {
                            uses[op as usize] -= 1;
                            if uses[op as usize] == 0 {
                                dead_q.push(op);
                            }
                        }
                    });
                }
            };
        for (b, blk) in self.blocks.iter().enumerate() {
            if !reached[b] {
                continue;
            }
            for &id in blk.phis.iter().chain(&blk.body) {
                if uses[id as usize] == 0 {
                    dead_q.push(id);
                }
            }
        }
        drop_dead_uses(&mut dead_q, &mut uses, &self.insts, &self.funcs);

        let mut changed = false;
        let block_count = self.blocks.len();
        for b in (0..block_count).rev() {
            if !reached[b] {
                continue;
            }
            for idx in (0..self.blocks[b].body.len()).rev() {
                let s_id = self.blocks[b].body[idx];
                if uses[s_id as usize] == 0 {
                    continue;
                }
                let Op::Select(cond, t, f) = self.insts[s_id as usize].op else {
                    continue;
                };
                let mut stack = vec![(t, true), (f, false)];
                let mut seen = HashSet::new();
                while let Some((val, want)) = stack.pop() {
                    let V::Inst(u) = val else {
                        continue;
                    };
                    if uses[u as usize] != 1
                        || !seen.insert(u)
                        || !is_safe_passthrough(u, &self.insts, &self.funcs)
                    {
                        continue;
                    }
                    let mut op = self.insts[u as usize].op.clone();
                    let mut local_changed = false;
                    let mut next = Vec::new();
                    map_operands(&mut op, |v| {
                        if let V::Inst(s2) = v
                            && let Op::Select(c2, t2, f2) = self.insts[s2 as usize].op
                            && c2 == cond
                        {
                            let chosen = if want { t2 } else { f2 };
                            if chosen != v {
                                if uses[s2 as usize] > 0 {
                                    uses[s2 as usize] -= 1;
                                    if uses[s2 as usize] == 0 {
                                        dead_q.push(s2);
                                    }
                                }
                                if let V::Inst(cn) = chosen {
                                    uses[cn as usize] += 1;
                                }
                                drop_dead_uses(&mut dead_q, &mut uses, &self.insts, &self.funcs);
                                local_changed = true;
                                next.push(chosen);
                                return chosen;
                            }
                        }
                        next.push(v);
                        v
                    });
                    if local_changed {
                        self.insts[u as usize].op = op;
                        changed = true;
                    }
                    for nv in next {
                        stack.push((nv, want));
                    }
                }
            }
        }
        changed
    }
}
