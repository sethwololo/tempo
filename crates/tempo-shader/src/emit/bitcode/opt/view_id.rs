//! The inputs each output of a vertex or pixel program depends on
//! ([`super::VIEW_ID`]), for the view-id state and the `PSV0` part, which
//! otherwise say every output depends on every input.
//!
//! An output scalar depends on an input scalar where the value stored to
//! it is computed from a read of that input, where a branch on such a
//! value decides whether the store runs (the blocks between a branch and
//! the block every path from it meets again), or where one decides a
//! discard. Every store to memory is taken to reach every load, and an
//! operation that reads other lanes (a wave or quad operation, a
//! derivative, a sample with an implicit level) depends on what decides
//! whether its block runs.
//!
//! From vodka `crates/larp-shader/src/emit/bitcode/opt.rs`
//! (`view_id_deps`, `LARP_EXACT_VIEW_ID`), kept in its shape.

use super::super::{Module, Op, Term, V, for_each_operand, successors};
use crate::emit::container::SigElement;

impl Module {
    /// For each input scalar (row * 4 + column) of a vertex or pixel
    /// program, the output scalars that depend on it, a bit each; `None`
    /// where either side has none or more than 128.
    pub(crate) fn view_id_deps(
        &self,
        inputs: &[SigElement],
        outputs: &[SigElement],
        ni: u32,
        no: u32,
    ) -> Option<Vec<u128>> {
        if ni == 0 || no == 0 || ni > 128 || no > 128 || self.blocks.is_empty() {
            return None;
        }
        let nb = self.blocks.len();
        let reached = self.reached();
        let exit = nb;
        let words = (nb + 1).div_ceil(64);
        let bit_get = |bits: &[u64], idx: usize| (bits[idx / 64] >> (idx % 64)) & 1 != 0;
        let bit_set = |bits: &mut [u64], idx: usize| bits[idx / 64] |= 1u64 << (idx % 64);

        let mut rpreds: Vec<Vec<usize>> = vec![Vec::new(); nb + 1];
        for (b, blk) in self.blocks.iter().enumerate() {
            if !reached[b] {
                continue;
            }
            let succs = successors(blk.term);
            if succs.is_empty() {
                rpreds[exit].push(b);
            } else {
                for &s in &*succs {
                    if s < nb && reached[s] {
                        rpreds[s].push(b);
                    }
                }
            }
        }
        let mut exit_reach = vec![false; nb + 1];
        let mut stack = vec![exit];
        exit_reach[exit] = true;
        while let Some(cur) = stack.pop() {
            for &p in &rpreds[cur] {
                if !exit_reach[p] {
                    exit_reach[p] = true;
                    stack.push(p);
                }
            }
        }

        let mut pdom = vec![vec![!0u64; words]; nb + 1];
        pdom[exit].fill(0);
        bit_set(&mut pdom[exit], exit);
        let mut tmp = vec![0u64; words];
        loop {
            let mut changed = false;
            for b in (0..nb).rev() {
                if !exit_reach[b] {
                    continue;
                }
                let succs = successors(self.blocks[b].term);
                let mut first = true;
                if succs.is_empty() {
                    tmp.copy_from_slice(&pdom[exit]);
                    first = false;
                } else {
                    for &s in &*succs {
                        if s < nb && exit_reach[s] {
                            if first {
                                tmp.copy_from_slice(&pdom[s]);
                                first = false;
                            } else {
                                for k in 0..words {
                                    tmp[k] &= pdom[s][k];
                                }
                            }
                        }
                    }
                }
                if first {
                    continue;
                }
                bit_set(&mut tmp, b);
                if tmp != pdom[b] {
                    pdom[b].copy_from_slice(&tmp);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        let mut ctrl_targets: Vec<Vec<usize>> = vec![Vec::new(); nb];
        let mut visited = vec![false; nb];
        let mut q = Vec::new();
        for b in 0..nb {
            if !reached[b] {
                continue;
            }
            let Some(Term::CondBr(_, t, f)) = self.blocks[b].term else {
                continue;
            };
            if t == f {
                continue;
            }
            visited.fill(false);
            q.clear();
            for s in [t, f] {
                if s < nb
                    && reached[s]
                    && !visited[s]
                    && !(exit_reach[b] && s != b && bit_get(&pdom[b], s))
                {
                    visited[s] = true;
                    q.push(s);
                }
            }
            let mut head = 0;
            while head < q.len() {
                let x = q[head];
                head += 1;
                for &s in &*successors(self.blocks[x].term) {
                    if s < nb
                        && reached[s]
                        && !visited[s]
                        && !(exit_reach[b] && s != b && bit_get(&pdom[b], s))
                    {
                        visited[s] = true;
                        q.push(s);
                    }
                }
            }
            ctrl_targets[b].extend_from_slice(&q);
        }

        let all_in: u128 = if ni == 128 {
            u128::MAX
        } else {
            (1u128 << ni) - 1
        };
        let elem_mask = |el: &SigElement, limit: u32| -> u128 {
            let Some(r) = el.row else { return 0 };
            let mut m = 0u128;
            for c in 0..u32::from(el.cols) {
                let idx = r * 4 + u32::from(el.col) + c;
                if idx < limit {
                    m |= 1u128 << idx;
                }
            }
            m
        };
        let input_bits = |sig_v: V, row_v: V, col_v: V| -> u128 {
            let Some(sig_id) = self.int_value(sig_v).and_then(|v| usize::try_from(v).ok()) else {
                return all_in;
            };
            let Some(el) = inputs.get(sig_id) else {
                return all_in;
            };
            let Some(base_row) = el.row else {
                return 0;
            };
            if let (Some(r), Some(c)) = (self.int_value(row_v), self.int_value(col_v))
                && let (Ok(r), Ok(c)) = (u32::try_from(r), u32::try_from(c))
            {
                let idx = (base_row + r) * 4 + u32::from(el.col) + c;
                if idx < ni {
                    return 1u128 << idx;
                }
            }
            elem_mask(el, ni)
        };

        #[derive(Clone, Copy)]
        enum DepCall {
            None,
            Input,
            Discard,
            CrossLane,
            StoreOutput,
        }
        let call_dep: Vec<DepCall> = self
            .funcs
            .iter()
            .map(|f| {
                let name = f.name.strip_prefix("dx.op.").unwrap_or(f.name.as_str());
                if name.starts_with("loadInput.")
                    || name.starts_with("attributeAtVertex.")
                    || name.starts_with("evalSnapped.")
                    || name.starts_with("evalSampleIndex.")
                    || name.starts_with("evalCentroid.")
                {
                    DepCall::Input
                } else if name == "discard" {
                    DepCall::Discard
                } else if name.starts_with("storeOutput.") {
                    DepCall::StoreOutput
                } else if name.starts_with("wave")
                    || name.starts_with("quad")
                    || name.starts_with("deriv")
                    || name.starts_with("sample.")
                    || name.starts_with("sampleBias.")
                    || name.starts_with("sampleCmp.")
                    || name == "calculateLOD"
                {
                    DepCall::CrossLane
                } else {
                    DepCall::None
                }
            })
            .collect();

        let mut inst_dep = vec![0u128; self.insts.len()];
        let mut block_ctrl = vec![0u128; nb];
        let mut mem_dep = 0u128;
        let mut global_dep = 0u128;

        loop {
            let mut changed = false;
            for b in 0..nb {
                if !reached[b] {
                    continue;
                }
                for &p in &self.blocks[b].phis {
                    let mut d = inst_dep[p as usize];
                    if let Op::Phi(arms) = &self.insts[p as usize].op {
                        for &(v, pred_b) in arms {
                            if let V::Inst(idx) = v {
                                d |= inst_dep[idx as usize];
                            }
                            if pred_b < nb {
                                d |= block_ctrl[pred_b];
                            }
                        }
                    }
                    if d != inst_dep[p as usize] {
                        inst_dep[p as usize] = d;
                        changed = true;
                    }
                }
                let ctrl = block_ctrl[b];
                for &i in &self.blocks[b].body {
                    let inst = &self.insts[i as usize];
                    let mut d = inst_dep[i as usize];
                    for_each_operand(&inst.op, |v| {
                        if let V::Inst(idx) = v {
                            d |= inst_dep[idx as usize];
                        }
                    });
                    match &inst.op {
                        Op::Store(..) => {
                            let next = mem_dep | d | ctrl;
                            if next != mem_dep {
                                mem_dep = next;
                                changed = true;
                            }
                        }
                        Op::Load(..) => {
                            d |= mem_dep;
                        }
                        Op::Call(f, args) => match call_dep[*f as usize] {
                            DepCall::Input => {
                                if args.len() >= 4 {
                                    d |= input_bits(args[1], args[2], args[3]);
                                } else {
                                    d |= all_in;
                                }
                            }
                            DepCall::Discard => {
                                let next = global_dep | d | ctrl;
                                if next != global_dep {
                                    global_dep = next;
                                    changed = true;
                                }
                            }
                            DepCall::CrossLane => {
                                d |= ctrl;
                            }
                            DepCall::StoreOutput | DepCall::None => {}
                        },
                        _ => {}
                    }
                    if d != inst_dep[i as usize] {
                        inst_dep[i as usize] = d;
                        changed = true;
                    }
                }
                if let Some(Term::CondBr(cond, _, _)) = self.blocks[b].term {
                    let mut cd = ctrl;
                    if let V::Inst(idx) = cond {
                        cd |= inst_dep[idx as usize];
                    }
                    if cd != 0 {
                        for &target in &ctrl_targets[b] {
                            let next = block_ctrl[target] | cd;
                            if next != block_ctrl[target] {
                                block_ctrl[target] = next;
                                changed = true;
                            }
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }

        let mut out_dep = vec![0u128; no as usize];
        for b in 0..nb {
            if !reached[b] {
                continue;
            }
            let base = block_ctrl[b] | global_dep;
            for &i in &self.blocks[b].body {
                let Op::Call(f, args) = &self.insts[i as usize].op else {
                    continue;
                };
                if !matches!(call_dep[*f as usize], DepCall::StoreOutput) || args.len() < 5 {
                    continue;
                }
                let mut d = base;
                for &v in &args[1..5] {
                    if let V::Inst(idx) = v {
                        d |= inst_dep[idx as usize];
                    }
                }
                let Some(sig_id) = self
                    .int_value(args[1])
                    .and_then(|v| usize::try_from(v).ok())
                else {
                    for slot in &mut out_dep {
                        *slot |= d;
                    }
                    continue;
                };
                let Some(el) = outputs.get(sig_id) else {
                    for slot in &mut out_dep {
                        *slot |= d;
                    }
                    continue;
                };
                let Some(base_row) = el.row else {
                    continue;
                };
                if let (Some(r), Some(c)) = (self.int_value(args[2]), self.int_value(args[3]))
                    && let (Ok(r), Ok(c)) = (u32::try_from(r), u32::try_from(c))
                {
                    let out_idx = (base_row + r) * 4 + u32::from(el.col) + c;
                    if (out_idx as usize) < out_dep.len() {
                        out_dep[out_idx as usize] |= d;
                    }
                } else {
                    let mask = elem_mask(el, no);
                    for (o, slot) in out_dep.iter_mut().enumerate() {
                        if (mask >> o) & 1 != 0 {
                            *slot |= d;
                        }
                    }
                }
            }
        }

        let mut in_to_out = vec![0u128; ni as usize];
        for (o, &in_mask) in out_dep.iter().enumerate() {
            let mut m = in_mask;
            while m != 0 {
                let i = m.trailing_zeros() as usize;
                if i < in_to_out.len() {
                    in_to_out[i] |= 1u128 << o;
                }
                m &= m - 1;
            }
        }
        Some(in_to_out)
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{Attr, Module, Term, Ty, V, pred};
    use super::*;

    fn element(row: u32, cols: u8) -> SigElement {
        SigElement {
            name: "A".into(),
            index: row,
            kind: 0,
            comp: 9,
            interp: 0,
            row: Some(row),
            col: 0,
            cols,
            usage: (1 << cols) - 1,
            half: false,
        }
    }

    /// A call of `dx.op.<suffix>` with `opcode` first.
    fn call(m: &mut Module, b: usize, suffix: &str, ret: Ty, opcode: u32, args: &[V]) -> V {
        let i32t = m.int(32);
        let mut params = vec![i32t];
        params.extend(args.iter().map(|&a| m.type_of(a)));
        let fty = m.func_ty(ret, params);
        m.ptr(fty);
        let attr = if suffix.starts_with("loadInput") {
            Attr::ReadNone
        } else {
            Attr::NoUnwind
        };
        let f = m.function(&format!("dx.op.{suffix}"), fty, Some(attr), false);
        let mut all = vec![m.i32(opcode)];
        all.extend_from_slice(args);
        m.call(b, f, all)
    }

    #[test]
    fn an_output_depends_on_the_inputs_its_value_and_its_branch_read() {
        let mut m = Module::default();
        let (f32t, i32t, void) = (m.float(), m.int(32), m.void());
        let fty = m.func_ty(void, vec![]);
        m.ptr(fty);
        m.function("main", fty, None, true);
        let (entry, then, end) = (m.new_block(), m.new_block(), m.new_block());
        let (k0, k1) = (m.i32(0), m.i32(1));
        let none = m.undef(i32t);
        let one = m.f32(1.0f32.to_bits());
        let zero = m.f32(0);
        // Inputs: element 0 at row 0 (two columns), element 1 at row 1.
        let a = call(&mut m, entry, "loadInput.f32", f32t, 4, &[k0, k0, k1, none]);
        let c = call(&mut m, entry, "loadInput.f32", f32t, 4, &[k1, k0, k0, none]);
        // Outputs: element 0 at row 0, element 1 at row 1 (two columns).
        // Scalar 0 is an input's value.
        call(&mut m, entry, "storeOutput.f32", void, 5, &[k0, k0, k0, a]);
        let test = m.cmp(entry, pred::OGT, c, zero);
        m.terminate(entry, Term::CondBr(test, then, end));
        // Scalar 5 is a constant stored where the other input says.
        call(&mut m, then, "storeOutput.f32", void, 5, &[k1, k0, k1, one]);
        m.terminate(then, Term::Br(end));
        // Scalar 4 is a constant stored on every path.
        call(&mut m, end, "storeOutput.f32", void, 5, &[k1, k0, k0, one]);
        m.terminate(end, Term::Ret);

        let inputs = [element(0, 2), element(1, 1)];
        let outputs = [element(0, 1), element(1, 2)];
        let deps = m.view_id_deps(&inputs, &outputs, 5, 6).unwrap();
        assert_eq!(deps, [0, 1 << 0, 0, 0, 1 << 5]);
    }

    #[test]
    fn a_discard_and_a_store_to_memory_reach_every_output_after_them() {
        let mut m = Module::default();
        let (f32t, i32t, void, i1t) = (m.float(), m.int(32), m.void(), m.int(1));
        let fty = m.func_ty(void, vec![]);
        m.ptr(fty);
        m.function("main", fty, None, true);
        let b = m.new_block();
        let (k0, k1) = (m.i32(0), m.i32(1));
        let none = m.undef(i32t);
        let zero = m.f32(0);
        let a = call(&mut m, b, "loadInput.f32", f32t, 4, &[k0, k0, k0, none]);
        let c = call(&mut m, b, "loadInput.f32", f32t, 4, &[k1, k0, k0, none]);
        // Input 0 decides a discard: every output depends on it.
        let test = m.cmp(b, pred::OGT, a, zero);
        let _ = i1t;
        call(&mut m, b, "discard", void, 82, &[test]);
        // Input 4 goes through memory to output 0.
        let cell = m.global("cell", f32t, 3);
        m.store(b, cell, c);
        let back = m.load(b, cell);
        call(&mut m, b, "storeOutput.f32", void, 5, &[k0, k0, k0, back]);
        let one = m.f32(1.0f32.to_bits());
        call(&mut m, b, "storeOutput.f32", void, 5, &[k0, k0, k1, one]);
        m.terminate(b, Term::Ret);

        let inputs = [element(0, 1), element(1, 1)];
        let outputs = [element(0, 2)];
        let deps = m.view_id_deps(&inputs, &outputs, 5, 2).unwrap();
        assert_eq!(deps, [0b11, 0, 0, 0, 0b01]);
    }
}
