//! Loops that count to a literal: a loop whose one back edge is taken on a
//! compare of a counter with a constant, where the counter starts at a
//! constant and is stepped by a constant once a pass, ends after a number
//! of passes the code states. The lowering leaves the iteration limit
//! (`lower::LOOP_LIMIT`) off such a loop: the limit is for a loop whose end
//! depends on data, and it cut these short where the title counts past it
//! (three pixel programs that take 1,024 samples a pixel were left after
//! 128: a run's loop report).
//!
//! The shape, on the IR's values: the header has one back edge, from a
//! block that ends in `s_cbranch_scc0` or `s_cbranch_scc1`; SCC there is
//! made by `s_cmp_*` or `s_cmpk_*` (32 bits) of a value with a constant;
//! that value is one of the header's joins plus a constant (through
//! `s_add_*`, `s_sub_*`, `s_addk_i32` of constants and plain copies: a
//! loop the title's compiler unrolled steps its counter several times a
//! pass), and the join takes a constant from every entry and itself plus a
//! constant from the back edge. The values are SSA, so each is that
//! function of the join wherever its instruction stands in the loop; a
//! scalar instruction runs in every thread that reaches it
//! (`structure::Structured::guards`), so every thread makes the same
//! passes.
//!
//! A lane loop the title also ends on such a count is left the limit off
//! too ([`Counted::bounded`]): its back edge is a lane branch, and the
//! counter's compare is made a mask of every lane and ORed into the lanes
//! that leave. 48 compute programs of a gameplay census loop that way for
//! up to 10,000 passes (#136986812880cead at 0x13d0, #7c1419b5888b6d38 at
//! 0x3114: `s_cmpk_gt_i32 s, 0x270f`, then `s_cselect` of EXEC or 0), past
//! the compute stage's 4,096, where the limit took a lane out of the
//! program before its stores. Most such loops end within 8 passes
//! (#002f8eb4802deb36 at 0x3a74 walks the eight corners of a cell, and a
//! lane leaves early on a threshold).

use std::collections::{HashMap, HashSet};

use crate::gfx10::{Fields, Operand};
use crate::ir::{Exit, Inst, Program, Reg, Value};
use crate::structure::{Atom, Bool, Bools, LaneExit, Structured};

/// The most passes a count is followed for. A loop that counts further is
/// not told from one that does not end, and keeps the limit.
const FOLLOWED: u32 = 1 << 20;

#[derive(Clone, Copy)]
enum Rel {
    Eq,
    Ne,
    Gt,
    Ge,
    Lt,
    Le,
}

fn holds(rel: Rel, signed: bool, a: u32, b: u32) -> bool {
    let order = if signed {
        (a as i32).cmp(&(b as i32))
    } else {
        a.cmp(&b)
    };
    match rel {
        Rel::Eq => order.is_eq(),
        Rel::Ne => order.is_ne(),
        Rel::Gt => order.is_gt(),
        Rel::Ge => order.is_ge(),
        Rel::Lt => order.is_lt(),
        Rel::Le => order.is_le(),
    }
}

fn immediate(op: Operand) -> Option<u32> {
    match op {
        // (the integers 0 to 64 and -1 to -16; not the floats and the flags)
        Operand::Const(c @ 128..=208) => crate::resource::inline(c),
        Operand::Literal(n) => Some(n),
        _ => None,
    }
}

/// A 32-bit scalar compare of a register with a constant: the relation,
/// whether it is signed, the constant, and the register's value.
fn compare(inst: &Inst) -> Option<(Rel, bool, u32, Value)> {
    let name = inst.name();
    let (immediate_form, rest) = match name.strip_prefix("s_cmpk_") {
        Some(rest) => (true, rest),
        None => (false, name.strip_prefix("s_cmp_")?),
    };
    let (rel, ty) = rest.split_once('_')?;
    let signed = match ty {
        "i32" => true,
        "u32" => false,
        _ => return None,
    };
    let rel = match rel {
        "eq" => Rel::Eq,
        "lg" => Rel::Ne,
        "gt" => Rel::Gt,
        "ge" => Rel::Ge,
        "lt" => Rel::Lt,
        "le" => Rel::Le,
        _ => return None,
    };
    let Fields::Sop { src, imm, .. } = &inst.fields else {
        return None;
    };
    let k = match (immediate_form, src.as_slice(), imm) {
        (true, [Operand::Scalar { dwords: 1, .. }], Some(k)) => {
            if signed {
                *k as i16 as i32 as u32
            } else {
                u32::from(*k)
            }
        }
        (false, [Operand::Scalar { dwords: 1, .. }, k], _) => immediate(*k)?,
        _ => return None,
    };
    let [(Reg::S(_), v)] = inst.reads.as_slice() else {
        return None;
    };
    Some((rel, signed, k, *v))
}

/// A register stepped by a constant: the value stepped and the step.
fn stepped(inst: &Inst) -> Option<(Value, u32)> {
    let Fields::Sop { src, imm, .. } = &inst.fields else {
        return None;
    };
    let [(Reg::S(_), from)] = inst.reads.as_slice() else {
        return None;
    };
    let step = match (inst.name(), src.as_slice(), imm) {
        ("s_add_i32" | "s_add_u32", [Operand::Scalar { dwords: 1, .. }, k], _)
        | ("s_add_i32" | "s_add_u32", [k, Operand::Scalar { dwords: 1, .. }], _) => immediate(*k)?,
        ("s_sub_i32" | "s_sub_u32", [Operand::Scalar { dwords: 1, .. }, k], _) => {
            immediate(*k)?.wrapping_neg()
        }
        ("s_addk_i32", [], Some(k)) => *k as i16 as i32 as u32,
        _ => return None,
    };
    (step != 0).then_some((*from, step))
}

/// A program's values by the instruction that makes each.
pub(super) struct Counted<'a> {
    p: &'a Program,
    made: HashMap<Value, (usize, usize)>,
}

impl<'a> Counted<'a> {
    pub(super) fn new(p: &'a Program) -> Self {
        let mut made = HashMap::new();
        for (b, block) in p.blocks.iter().enumerate() {
            for (i, inst) in block.insts.iter().enumerate() {
                for &(_, v) in &inst.writes {
                    made.insert(v, (b, i));
                }
            }
        }
        Self { p, made }
    }

    fn inst(&self, v: Value) -> Option<&'a Inst> {
        let &(b, i) = self.made.get(&v)?;
        Some(&self.p.blocks[b].insts[i])
    }

    /// `v`, or the value it is a plain copy of (`s_mov_b32` of a register).
    fn source(&self, mut v: Value) -> Value {
        for _ in 0..8 {
            let Some(inst) = self.inst(v) else { break };
            let Fields::Sop { src, .. } = &inst.fields else {
                break;
            };
            let ("s_mov_b32", [Operand::Scalar { dwords: 1, .. }], [(Reg::S(_), from)]) =
                (inst.name(), src.as_slice(), inst.reads.as_slice())
            else {
                break;
            };
            v = *from;
        }
        v
    }

    /// `v` as a value plus a constant: the value under its constant steps
    /// and plain copies.
    fn plus(&self, v: Value) -> (Value, u32) {
        let (mut v, mut by) = (self.source(v), 0u32);
        for _ in 0..64 {
            let Some((from, step)) = self.inst(v).and_then(stepped) else {
                break;
            };
            by = by.wrapping_add(step);
            v = self.source(from);
        }
        (v, by)
    }

    /// The constant `v` is, where one instruction says so.
    fn constant(&self, v: Value) -> Option<u32> {
        let inst = self.inst(self.source(v))?;
        let Fields::Sop { src, imm, .. } = &inst.fields else {
            return None;
        };
        match (inst.name(), src.as_slice(), imm) {
            ("s_mov_b32", [k], _) => immediate(*k),
            ("s_movk_i32", [], Some(k)) => Some(*k as i16 as i32 as u32),
            _ => None,
        }
    }

    /// The passes the loop at `header` makes each time it is entered, if it
    /// counts to a literal (the module's comment). `back` tells the
    /// header's predecessors that are back edges.
    pub(super) fn passes(&self, header: usize, back: impl Fn(usize) -> bool) -> Option<u32> {
        let (at, from, via) = self.latch(header, back)?;
        let l = &self.p.blocks[from];
        let Exit::Branch { taken, not_taken } = l.exit else {
            return None;
        };
        if (taken == via) == (not_taken == via) {
            return None;
        }
        let branch = l.insts.last()?;
        let on = match branch.name() {
            "s_cbranch_scc1" => true,
            "s_cbranch_scc0" => false,
            _ => return None,
        };
        // The back edge is taken while the compare gives this.
        let stays = on == (taken == via);
        let scc = branch.reads.iter().find(|r| r.0 == Reg::Scc)?.1;
        self.first_pass(header, at, scc, !stays)
    }

    /// The passes after which no lane is left in the loop at `header`, each time it is
    /// entered, where its one back edge is a lane branch that no lane takes once a counter of
    /// the loop's passes compares as it leaves on: the console's lane loop that also ends on a
    /// count, the counter's compare made a mask of every lane (`s_cmpk_gt_i32 s, 9999`,
    /// `s_cselect_b64 m, exec, 0`) and ORed into the lanes that leave. The counter has the
    /// shape of [`Self::passes`]'s, so every lane makes the same count of passes it is in the
    /// loop for (it starts with the loop and is stepped once a pass), and the limit of
    /// `lower::LOOP_LIMIT` is for a loop whose end depends on data only. The lane masks the
    /// loop carries take what [`Joins`] finds they can be together.
    pub(super) fn bounded(
        &self,
        st: &Structured,
        header: usize,
        back: impl Fn(usize) -> bool,
    ) -> Option<u32> {
        let (at, from, via) = self.latch(header, back)?;
        let LaneExit::Branch {
            when,
            taken,
            not_taken,
        } = *st.exits.get(from)?
        else {
            return None;
        };
        if (taken == via) == (not_taken == via) {
            return None;
        }
        // A lane goes back where `when` is this.
        let stays = taken == via;
        let counts: Vec<(Bool, u32)> = st
            .bools
            .support(when)
            .into_iter()
            .filter_map(|atom| match atom {
                Atom::Uniform(scc) => Some((st.bools.of(atom)?, scc)),
                _ => None,
            })
            .filter_map(|(counted, scc)| Some((counted, self.first_pass(header, at, scc, true)?)))
            .collect();
        if counts.is_empty() {
            return None;
        }
        let joins = Joins::new(st, &self.p.blocks[header], at, when)?;
        counts
            .into_iter()
            .filter(|&(counted, _)| !joins.meet(&st.bools, &[(counted, true), (when, stays)]))
            .map(|(_, n)| n)
            .min()
    }

    /// The one back edge into `header` (`back` tells which predecessors are): its place among
    /// the header's predecessors, the block whose branch it leaves from, and the block that
    /// side of the branch goes to. The back edge's own block is that block, or the end of a
    /// chain of blocks that each have one predecessor and jump on, which every pass that goes
    /// back runs whole: the title's compiler gives a back edge a block of its own, before the
    /// header, that sets EXEC to the lanes still in a lane loop (`s_and_b64 exec, ..`) or
    /// does the end of a pass (the selects of a loop that counts to 4).
    fn latch(&self, header: usize, back: impl Fn(usize) -> bool) -> Option<(usize, usize, usize)> {
        let h = &self.p.blocks[header];
        let mut latches = h.preds.iter().enumerate().filter(|&(_, &q)| back(q));
        let (at, &latch) = latches.next()?;
        if latches.next().is_some() {
            return None;
        }
        let (mut from, mut via) = (latch, header);
        for _ in 0..8 {
            let block = &self.p.blocks[from];
            if !matches!(block.exit, Exit::Jump(_)) {
                break;
            }
            let [q] = block.preds.as_slice() else {
                return None;
            };
            (from, via) = (*q, from);
        }
        Some((at, from, via))
    }

    /// The first pass (1, 2, ...) of the loop at `header` (its back edge the predecessor at
    /// `at`) in which the compare that makes SCC `scc` gives `gives`, where it compares a
    /// counter of the loop's passes with a literal: one of the header's joins plus a
    /// constant, the join taking a constant from every entry and itself plus a constant from
    /// the back edge. None past [`FOLLOWED`] passes, or for any other compare.
    fn first_pass(&self, header: usize, at: usize, scc: Value, gives: bool) -> Option<u32> {
        let h = &self.p.blocks[header];
        let (rel, signed, k, tested) = compare(self.inst(scc)?)?;
        // The join the test reads, and what the back edge gives it.
        let (join, ahead) = self.plus(tested);
        let join = h.phis.iter().find(|f| f.value == join)?;
        if join.args.len() != h.preds.len() {
            return None;
        }
        let (mut start, mut step) = (None, 0);
        for (i, &arg) in join.args.iter().enumerate() {
            if i == at {
                let (from, by) = self.plus(arg);
                if from != join.value || by == 0 {
                    return None;
                }
                step = by;
            } else {
                let c = self.constant(arg)?;
                if start.is_some_and(|s| s != c) {
                    return None;
                }
                start = Some(c);
            }
        }
        let mut c = start?;
        for n in 1..=FOLLOWED {
            if holds(rel, signed, c.wrapping_add(ahead), k) == gives {
                return Some(n);
            }
            c = c.wrapping_add(step);
        }
        None
    }
}

/// The lane masks a loop carries ([`Atom::Phi`]s of its header) that a condition reads, and
/// the values a lane's bits of them can take together at the header: those from the loop's
/// entries, and those the back edge gives from them, until no more come. A mask the loop
/// keeps beside EXEC (the lanes still in it, `s[78:79]` of the title's lane loop) is then no
/// longer free: a lane in it is in EXEC at every pass, which the masks' values one by one do
/// not say. The values found are all a lane can have, and may be more: the back edge's
/// conditions over other atoms take every value of those.
struct Joins {
    /// The masks' conditions, and each one's condition at each predecessor of the header.
    masks: Vec<(Bool, Vec<Bool>)>,
    /// The values found, a bit a mask.
    found: Vec<u32>,
}

impl Joins {
    /// The most masks followed: past that, the loop keeps the limit.
    const MOST: usize = 4;

    /// The masks at `header` that `when` reads, and those their conditions over the back
    /// edge (the predecessor at `at`) read in turn.
    fn new(st: &Structured, header: &crate::ir::Block, at: usize, when: Bool) -> Option<Self> {
        let mut masks: Vec<(Bool, Vec<Bool>)> = Vec::new();
        let (mut seen, mut next) = (HashSet::new(), st.bools.support(when));
        while let Some(atom) = next.pop() {
            let Atom::Phi(v) = atom else { continue };
            if !seen.insert(v) || !header.phis.iter().any(|f| f.value == v) {
                continue;
            }
            let ins = st.phi_masks.get(&v)?;
            if ins.len() != header.preds.len() || masks.len() == Self::MOST {
                return None;
            }
            next.extend(st.bools.support(ins[at]));
            masks.push((st.bools.of(atom)?, ins.clone()));
        }
        let k = masks.len();
        let mut found: Vec<u32> = Vec::new();
        for (i, _) in header.preds.iter().enumerate().filter(|&(i, _)| i != at) {
            for values in 0..1u32 << k {
                let all: Vec<(Bool, bool)> = masks
                    .iter()
                    .enumerate()
                    .map(|(j, (_, ins))| (ins[i], values >> j & 1 != 0))
                    .collect();
                if !found.contains(&values) && st.bools.meet(&all) {
                    found.push(values);
                }
            }
        }
        let mut done = 0;
        while done < found.len() {
            let now = found[done];
            done += 1;
            for values in 0..1u32 << k {
                if found.contains(&values) {
                    continue;
                }
                let all: Vec<(Bool, bool)> = masks
                    .iter()
                    .enumerate()
                    .flat_map(|(j, (b, ins))| {
                        [(*b, now >> j & 1 != 0), (ins[at], values >> j & 1 != 0)]
                    })
                    .collect();
                if st.bools.meet(&all) {
                    found.push(values);
                }
            }
        }
        Some(Self { masks, found })
    }

    /// Whether some lane meets every condition of `all` ([`Bools::meet`]) with its masks at
    /// one of the values found.
    fn meet(&self, bools: &Bools, all: &[(Bool, bool)]) -> bool {
        self.found.iter().any(|&values| {
            let mut with = all.to_vec();
            with.extend(
                self.masks
                    .iter()
                    .enumerate()
                    .map(|(j, (b, _))| (*b, values >> j & 1 != 0)),
            );
            bools.meet(&with)
        })
    }
}
