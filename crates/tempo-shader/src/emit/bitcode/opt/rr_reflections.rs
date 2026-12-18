//! The title's denoiser of its opaque ray-traced reflections, held back
//! while DLSS Ray Reconstruction denoises
//! (`crate::emit::by_hash::rr_variant_of`): two passes of our own over the
//! translation of three of the title's programs, which find what they
//! change by its shape and leave a program without it as it is.
//!
//! - [`Module::cap_rt_temporal_resolve`], for the temporal resolve
//!   (`CS_TemporalResolve2_Opaque_FrameStatistics`): its blend of the
//!   history into the frame's reflections is capped (the variant's default,
//!   at 0.9), or left out.
//! - [`Module::bypass_rt_spatial_filter`], for the two neighbour blurs
//!   before it (`CS_SpatialFilter_Std`, `CS_SpatialFilter`): their sample
//!   count is made 0, the path the programs themselves take for a mirror
//!   (an experiment's switch alone: the blurs are kept by default).
//!
//! What the programs do and the shapes looked for:
//! `docs/notes/rt-reflection-denoiser.md`.
//!
//! Ported from larp-frontier (`crates/larp-shader/src/emit/bitcode/opt.rs`,
//! GPL-3.0-or-later), which ported them from rickestrickster/larp
//! v1.3.0-rr-release (GPL-3.0-or-later,
//! `crates/larp-shader/src/emit/bitcode/opt.rs`); kept in their shape.

use std::collections::{HashMap, HashSet};

use super::super::{Bin, Cast, Const, Inst, Module, Op, Term, Ty, V, pred};
use super::{map_operands, resolve};

impl Module {
    /// Adjusts the history blend of the opaque reflections' temporal
    /// resolve, `FMad(history - current, history_weight, current)` (where
    /// `history_weight` derives from `FMax(0.25, ...)`):
    /// - `cap <= 0.0`: replaces the `FMad`s with `current` directly (the
    ///   frame's own rays; the clean-up strips the history reads no longer
    ///   used).
    /// - `0.0 < cap < 1.0`: clamps `history_weight` by `FMin(weight, cap)`
    ///   (`0.75`: about four frames of reprojected accumulation instead of
    ///   the title's thirty-odd, with their lag and smear).
    ///
    /// The number of blends changed.
    pub(crate) fn cap_rt_temporal_resolve(&mut self, cap: f32) -> usize {
        let (Some(&bin_f32), Some(&ter_f32)) = (
            self.func_ids.get("dx.op.binary.f32"),
            self.func_ids.get("dx.op.tertiary.f32"),
        ) else {
            return 0;
        };
        let is_i32 = |consts: &[(Ty, Const)], v: V, want: i64| matches!(v, V::Const(c) if matches!(consts.get(c as usize), Some((_, Const::Int(k))) if *k == want));
        // (The lowering gives a literal of the console code as an integer
        // cast to a float: `float_k` reads both forms.)
        let is_quarter = |m: &Self, v: V| m.float_k(v).is_some_and(|k| k.to_bits() == 0x3E80_0000);
        // FMax (35) with 0.25 on either side: the weight's floor.
        let mut weights = HashSet::new();
        for (i, inst) in self.insts.iter().enumerate() {
            if let Op::Call(f, args) = &inst.op
                && *f == bin_f32
                && args.len() == 3
                && is_i32(&self.consts, args[0], 35)
                && (is_quarter(self, args[1]) || is_quarter(self, args[2]))
            {
                weights.insert(V::Inst(i as u32));
            }
        }
        if weights.is_empty() {
            return 0;
        }
        loop {
            let before = weights.len();
            for (i, inst) in self.insts.iter().enumerate() {
                let propagate = match &inst.op {
                    Op::Select(_, a, b) => weights.contains(a) || weights.contains(b),
                    Op::Cast(Cast::Bitcast, x) => weights.contains(x),
                    Op::Phi(arms) => arms.iter().any(|(v, _)| weights.contains(v)),
                    _ => false,
                };
                if propagate {
                    weights.insert(V::Inst(i as u32));
                }
            }
            if weights.len() == before {
                break;
            }
        }
        if cap <= 0.0 {
            // FMad (46) by a weight: the current value in its place.
            let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
            let mut replaced = 0usize;
            for (i, inst) in self.insts.iter().enumerate() {
                if let Op::Call(f, args) = &inst.op
                    && *f == ter_f32
                    && args.len() == 4
                    && is_i32(&self.consts, args[0], 46)
                    && self.blend_weight(&weights, args).is_some()
                {
                    repl[i] = Some(args[3]);
                    replaced += 1;
                }
            }
            if replaced == 0 {
                return 0;
            }
            self.replace_all(&repl);
            return replaced;
        }

        // Clamp mode (`0.0 < cap < 1.0`): `FMin(weight, cap)` right before
        // each matched `FMad` in its block (one clamp per block and weight).
        let op_fmin = self.i32(36);
        let c_cap = self.f32(cap.to_bits());
        let f32t = self.float();
        let mut clamped_count = 0usize;
        for b in 0..self.blocks.len() {
            let mut new_body = Vec::with_capacity(self.blocks[b].body.len() + 2);
            let mut clamped_in_block: HashMap<V, V> = HashMap::new();
            let old_body = std::mem::take(&mut self.blocks[b].body);
            for inst_id in old_body {
                let matched_slot = match &self.insts[inst_id as usize].op {
                    Op::Call(f, args)
                        if *f == ter_f32
                            && args.len() == 4
                            && is_i32(&self.consts, args[0], 46) =>
                    {
                        self.blend_weight(&weights, args)
                    }
                    _ => None,
                };
                if let Some((slot, w)) = matched_slot {
                    let capped = *clamped_in_block.entry(w).or_insert_with(|| {
                        let new_id = self.insts.len() as u32;
                        self.insts.push(Inst {
                            ty: f32t,
                            op: Op::Call(bin_f32, vec![op_fmin, w, c_cap]),
                        });
                        new_body.push(new_id);
                        V::Inst(new_id)
                    });
                    if let Op::Call(_, args) = &mut self.insts[inst_id as usize].op {
                        args[slot] = capped;
                    }
                    clamped_count += 1;
                }
                new_body.push(inst_id);
            }
            self.blocks[b].body = new_body;
        }
        clamped_count
    }

    /// Takes the opaque reflections' two neighbour blurs onto the path they
    /// have for a sample count of 0 (a mirror's): the `i32` count tested
    /// against 0 in front of the blur's loop, which is known by the
    /// multiplier of its random numbers (`0x915F_77F5`), is made 0.
    ///
    /// The reflections are traced one ray to a 2x2 quad of pixels; the blur
    /// spreads each over a wide kernel that moves every frame, which turns
    /// noise a pixel wide into blotches several wide that flicker, and Ray
    /// Reconstruction keeps those as if they were light. With no samples
    /// every pixel of a quad reads its quad's own ray (weight 1), and the
    /// program still does the rest of its work: the sky where no ray hit,
    /// the colour decode, the hit distance and the normal it writes.
    ///
    /// The number of counts made 0.
    pub(crate) fn bypass_rt_spatial_filter(&mut self) -> usize {
        const PCG_MUL: u64 = 0x915F_77F5;
        let has_pcg_mul = |m: &Self, mut blk: usize| -> bool {
            if m.blocks[blk].body.is_empty()
                && let Some(Term::Br(next)) = m.blocks[blk].term
            {
                blk = next;
            }
            m.blocks[blk].body.iter().any(|&id| {
                matches!(
                    m.insts[id as usize].op,
                    Op::Bin(Bin::Mul, a, b)
                        if m.int_k(a) == Some((32, PCG_MUL)) || m.int_k(b) == Some((32, PCG_MUL))
                )
            })
        };
        let mut targets = Vec::new();
        for b in 0..self.blocks.len() {
            let Some(Term::CondBr(V::Inst(cmp_id), t_blk, f_blk)) = self.blocks[b].term else {
                continue;
            };
            if t_blk == f_blk {
                continue;
            }
            let Op::Cmp(p, a, b_op) = self.insts[cmp_id as usize].op else {
                continue;
            };
            let pcg_blk = match p {
                pred::NE => t_blk,
                pred::EQ => f_blk,
                _ => continue,
            };
            let sample_inst = if self.int_k(a) == Some((32, 0)) {
                b_op
            } else if self.int_k(b_op) == Some((32, 0)) {
                a
            } else {
                continue;
            };
            let V::Inst(sample_id) = sample_inst else {
                continue;
            };
            if self.int_bits(self.insts[sample_id as usize].ty) == Some(32)
                && has_pcg_mul(self, pcg_blk)
                && !targets.contains(&sample_id)
            {
                targets.push(sample_id);
            }
        }
        if targets.is_empty() {
            return 0;
        }
        let zero = self.i32(0);
        let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
        for &id in &targets {
            repl[id as usize] = Some(zero);
        }
        self.replace_all(&repl);
        targets.len()
    }

    /// For the arguments of an `FMad` (its opcode first): the place and the
    /// value of the weight among its two factors, if it is the blend looked
    /// for, `FMad(history - current, weight, current)` with the factors in
    /// either order. The difference's second term must be the addend: a
    /// register that held the weight holds other values later in the
    /// program, and where the translation joins the two, a product of such a
    /// value is no blend (the luma sum after the resolve's blend is one, on a
    /// host of 64-lane waves).
    fn blend_weight(&self, weights: &HashSet<V>, args: &[V]) -> Option<(usize, V)> {
        // (A register's value goes through integer casts: the value under
        // them.)
        let under = |mut v: V| {
            while let V::Inst(i) = v
                && let Op::Cast(Cast::Bitcast, x) = self.insts[i as usize].op
            {
                v = x;
            }
            v
        };
        let (slot, other) = if weights.contains(&args[1]) {
            (1, args[2])
        } else if weights.contains(&args[2]) {
            (2, args[1])
        } else {
            return None;
        };
        let V::Inst(d) = under(other) else {
            return None;
        };
        match self.insts[d as usize].op {
            Op::Bin(Bin::Sub, _, current) if under(current) == under(args[3]) => {
                Some((slot, args[slot]))
            }
            _ => None,
        }
    }

    /// Every read of an instruction `repl` names, in a branch's condition, a
    /// phi or a body, reads its replacement.
    fn replace_all(&mut self, repl: &[Option<V>]) {
        for blk in &mut self.blocks {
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
}

#[cfg(test)]
mod tests {
    use super::super::super::Attr;
    use super::*;
    use crate::emit::shader::Shader;

    /// A float the passes know nothing of: a load from a global.
    fn unknown(s: &mut Shader, b: usize, name: &str) -> V {
        let ptr = s.m.global(name, s.t.f32, 3);
        s.m.load(b, ptr)
    }

    fn call(s: &mut Shader, b: usize, name: &str, op: u32, args: &[V]) -> V {
        s.op(b, name, Attr::ReadNone, s.t.f32, op, args)
    }

    fn args_of(m: &Module, v: V) -> Vec<V> {
        let V::Inst(i) = v else {
            panic!("expected an instruction")
        };
        let Op::Call(_, args) = &m.insts[i as usize].op else {
            panic!("expected a call")
        };
        args.clone()
    }

    /// The resolve's shape: a weight floored at 0.25 (the literal as the
    /// lowering gives it, an integer cast to a float) blends the history
    /// into the frame's value; another product by the same weight follows.
    fn resolve() -> (Shader, usize, [V; 5]) {
        let mut s = Shader::new(false);
        let b = s.entry;
        let (history, current, x, y) = (
            unknown(&mut s, b, "history"),
            unknown(&mut s, b, "current"),
            unknown(&mut s, b, "x"),
            unknown(&mut s, b, "y"),
        );
        let quarter = s.m.i32(0x3E80_0000);
        let quarter = s.m.cast(b, Cast::Bitcast, quarter, s.t.f32);
        let weight = call(&mut s, b, "binary.f32", 35, &[quarter, x]);
        // (through a register: an integer and back)
        let kept = s.m.cast(b, Cast::Bitcast, weight, s.t.i32);
        let weight = s.m.cast(b, Cast::Bitcast, kept, s.t.f32);
        let difference = s.m.bin(b, Bin::Sub, history, current);
        let blend = call(
            &mut s,
            b,
            "tertiary.f32",
            46,
            &[difference, weight, current],
        );
        let other = call(&mut s, b, "tertiary.f32", 46, &[y, weight, current]);
        let out = s.m.global("out", s.t.f32, 3);
        s.m.store(b, out, blend);
        let out = s.m.global("out2", s.t.f32, 3);
        s.m.store(b, out, other);
        s.m.terminate(b, Term::Ret);
        (s, b, [blend, other, weight, current, y])
    }

    #[test]
    fn the_history_blend_is_left_out_and_no_other_product() {
        let (mut s, b, [blend, other, weight, current, y]) = resolve();
        assert_eq!(s.m.cap_rt_temporal_resolve(0.0), 1);
        // What read the blend reads the frame's value; the other product
        // is as it was.
        let stored: Vec<V> = s.m.blocks[b]
            .body
            .iter()
            .filter_map(|&i| match s.m.insts[i as usize].op {
                Op::Store(_, v) => Some(v),
                _ => None,
            })
            .collect();
        assert_eq!(stored, [current, other]);
        assert_eq!(args_of(&s.m, other)[1..], [y, weight, current]);
        let _ = blend;
    }

    #[test]
    fn the_history_weight_is_capped_in_the_blend_alone() {
        let (mut s, _, [blend, other, weight, current, y]) = resolve();
        assert_eq!(s.m.cap_rt_temporal_resolve(0.75), 1);
        let capped = args_of(&s.m, blend)[2];
        assert_ne!(capped, weight);
        let cap = args_of(&s.m, capped);
        assert_eq!(s.m.int_k(cap[0]), Some((32, 36)));
        assert_eq!(cap[1], weight);
        assert_eq!(s.m.float_k(cap[2]), Some(0.75));
        assert_eq!(args_of(&s.m, other)[1..], [y, weight, current]);
    }

    #[test]
    fn a_program_without_the_blend_is_left_as_it_is() {
        let mut s = Shader::new(false);
        let b = s.entry;
        let (x, y, z) = (
            unknown(&mut s, b, "x"),
            unknown(&mut s, b, "y"),
            unknown(&mut s, b, "z"),
        );
        let half = s.m.f32(0.5f32.to_bits());
        let floor = call(&mut s, b, "binary.f32", 35, &[half, x]);
        let difference = s.m.bin(b, Bin::Sub, y, z);
        let lerp = call(&mut s, b, "tertiary.f32", 46, &[difference, floor, z]);
        let out = s.m.global("out", s.t.f32, 3);
        s.m.store(b, out, lerp);
        s.m.terminate(b, Term::Ret);
        assert_eq!(s.m.cap_rt_temporal_resolve(0.0), 0);
        assert_eq!(s.m.bypass_rt_spatial_filter(), 0);
    }

    #[test]
    fn the_blur_takes_no_samples() {
        let mut s = Shader::new(false);
        let entry = s.entry;
        let (blur, after) = (s.m.new_block(), s.m.new_block());
        let ptr = s.m.global("samples", s.t.i32, 3);
        let samples = s.m.load(entry, ptr);
        let zero = s.m.i32(0);
        let any = s.m.cmp(entry, pred::NE, samples, zero);
        s.m.terminate(entry, Term::CondBr(any, blur, after));
        // (the blur's random numbers)
        let seed = s.m.global("seed", s.t.i32, 3);
        let seed = s.m.load(blur, seed);
        let multiplier = s.m.i32(0x915F_77F5);
        let random = s.m.bin(blur, Bin::Mul, seed, multiplier);
        let out = s.m.global("out", s.t.i32, 3);
        s.m.store(blur, out, random);
        s.m.terminate(blur, Term::Br(after));
        s.m.terminate(after, Term::Ret);
        assert_eq!(s.m.bypass_rt_spatial_filter(), 1);
        let V::Inst(test) = any else {
            panic!("expected an instruction")
        };
        let Op::Cmp(_, count, _) = s.m.insts[test as usize].op else {
            panic!("expected a compare")
        };
        assert_eq!(s.m.int_k(count), Some((32, 0)));
    }
}
