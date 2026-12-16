//! Fast float math ([`super::FAST`]): the float rules that do not hold for
//! every operand. They take a float for a number that is no infinity and a
//! zero for a zero whatever its sign, as a compiler does under `fast`:
//! `x + 0`, `x * 1`, `x * 0`, `x - x`, a division by a constant as a
//! product by its reciprocal, maxima and minima without the test of two
//! zeros, a clamp to [0, 1] as one saturate, a product and a sum as one
//! multiply-add, a float narrowed to a half and widened again as the float,
//! and a legacy product as the plain one where its factors have a bound.
//!
//! What stays exact: the instructions a position, a depth or a clip or cull
//! distance is computed from, those a float class test reads, and a sum,
//! product or quotient with an operand that comes straight from an operation
//! that makes infinities or NaNs ([`Module::strict_fp_insts`]). Those are
//! written without the `fast` flags and are not made multiply-adds; the
//! folds of [`Module::simplify_fast`] apply to every float all the same, as
//! vodka's do.
//!
//! From vodka v0.7.6 (GPL-3.0-or-later), its `FAST_FP` pass, kept in its
//! shape: `crates/larp-shader/src/emit/bitcode/opt.rs` (`bounded`,
//! `negated_float`, `rounded_half_source`, `widened_half_source`,
//! `unary_float_arg`, `is_unit_interval`, `collect_finite_square_terms`,
//! `zero_when_terms_zero`, `simplify_legacy_muls`, `simplify_nextgen_idioms`,
//! `contract_non_strict_fmad`, and the rules of `simplify` under `fast_fp`,
//! here [`Module::simplify_fast`]) and `crates/larp-shader/src/emit/bitcode.rs`
//! (`is_provably_nonzero_float`). Vodka's `LARP_NEXTGEN_CODEGEN` is taken
//! as on, its default.

use std::collections::HashMap;

use super::super::{Attr, Bin, Cast, Inst, Module, Op, Term, TypeDef, V, for_each_operand, pred};

/// `dx.op.binary.f32`'s FMax and FMin.
const FMAX: i64 = 35;
const FMIN: i64 = 36;

impl Module {
    /// Says whether [`super::FAST`] is on for this module: the writer flags
    /// float arithmetic `fast` outside [`Self::strict_fp_insts`], and the
    /// clean-up applies this file's rules.
    pub fn set_fast_fp(&mut self, on: bool) {
        self.fast_fp = on;
    }

    /// The value the float instruction `i` has without it under
    /// [`super::FAST`], if any (a constant or an earlier value). May instead
    /// give `i` simpler operands or make it a simpler instruction (`changed`
    /// says so).
    pub(super) fn simplify_fast(&mut self, i: u32, changed: &mut bool) -> Option<V> {
        let ty = self.insts[i as usize].ty;
        if let Op::Bin(op, a, b) = self.insts[i as usize].op {
            return if matches!(self.types[ty.0 as usize], TypeDef::Float) {
                self.fast_bin(i, op, a, b, changed)
            } else {
                None
            };
        }
        let Op::Call(f, args) = &self.insts[i as usize].op else {
            return None;
        };
        let f = *f;
        let name = self.funcs[f as usize].name.as_str();
        match (name, args.as_slice()) {
            ("dx.op.binary.f32", &[code, a, b]) => match self.int_value(code) {
                Some(code @ (FMAX | FMIN)) => self.fast_min_max(i, code, a, b, changed),
                _ => None,
            },
            ("dx.op.tertiary.f32", &[code, a, b, c]) if self.int_value(code) == Some(46) => {
                self.fast_fmad(i, a, b, c, changed)
            }
            ("dx.op.unary.f32", &[code, a]) => self.fast_unary(i, f, code, a, changed),
            ("dx.op.legacyF16ToF32", &[code, bits]) if self.int_value(code) == Some(131) => {
                self.widened_half_source(bits)
            }
            _ => None,
        }
    }

    /// [`Self::simplify_fast`] for the float sum, difference, product or
    /// quotient `i`.
    fn fast_bin(&mut self, i: u32, op: Bin, a: V, b: V, changed: &mut bool) -> Option<V> {
        let fa = self.f32_value(a).filter(|x| x.is_finite());
        let fb = self.f32_value(b).filter(|x| x.is_finite());
        if let (Some(x), Some(y)) = (fa, fb) {
            let r = match op {
                Bin::Add => Some(x + y),
                Bin::Sub => Some(x - y),
                Bin::Mul => Some(x * y),
                Bin::SDiv if y != 0.0 => Some(x / y),
                _ => None,
            };
            if let Some(r) = r.filter(|r| r.is_finite()) {
                return Some(self.f32(r.to_bits()));
            }
        }
        match (op, fa, fb) {
            (Bin::Add, _, Some(0.0)) => Some(a),
            (Bin::Add, Some(0.0), _) => Some(b),
            (Bin::Sub, Some(0.0), _) => self.negated_float(b),
            (Bin::Sub, _, Some(0.0)) => Some(a),
            (Bin::Sub, _, _) if a == b => Some(self.f32(0)),
            (Bin::Mul, _, Some(1.0)) => Some(a),
            (Bin::Mul, Some(1.0), _) => Some(b),
            (Bin::Mul, _, Some(0.0)) => Some(self.f32(0)),
            (Bin::Mul, Some(0.0), _) => Some(self.f32(0)),
            (Bin::Mul, None, Some(y)) => {
                if let Some(na) = self.negated_float(a) {
                    let neg_y = self.f32((-y).to_bits());
                    self.insts[i as usize].op = Op::Bin(Bin::Mul, na, neg_y);
                    *changed = true;
                }
                None
            }
            (Bin::Mul, Some(x), None) => {
                if let Some(nb) = self.negated_float(b) {
                    let neg_x = self.f32((-x).to_bits());
                    self.insts[i as usize].op = Op::Bin(Bin::Mul, neg_x, nb);
                    *changed = true;
                }
                None
            }
            (Bin::SDiv, _, Some(1.0)) => Some(a),
            (Bin::SDiv, None, Some(y)) if y.is_normal() => {
                let inv = 1.0f32 / y;
                if inv.is_normal() {
                    let inv_v = self.f32(inv.to_bits());
                    self.insts[i as usize].op = Op::Bin(Bin::Mul, a, inv_v);
                    *changed = true;
                }
                None
            }
            _ => None,
        }
    }

    /// The operands of `v` when it is `dx.op.binary.f32` with the opcode
    /// `want`.
    fn bin_f32(&self, v: V, want: i64) -> Option<(V, V)> {
        let &[code, a, b] = self.call_args(v, "dx.op.binary.f32")? else {
            return None;
        };
        (self.int_value(code) == Some(want)).then_some((a, b))
    }

    /// [`Self::simplify_fast`] for the maximum (`op_code` [`FMAX`]) or
    /// minimum `i` of `a` and `b`.
    fn fast_min_max(&mut self, i: u32, op_code: i64, a: V, b: V, changed: &mut bool) -> Option<V> {
        if let (Some(ka), Some(kb)) = (self.float_k(a), self.float_k(b))
            && ka.is_finite()
            && kb.is_finite()
        {
            let res = if op_code == FMAX {
                ka.max(kb)
            } else {
                ka.min(kb)
            };
            return Some(self.f32(res.to_bits()));
        }
        if a == b {
            return Some(a);
        }
        for (v, k) in [(a, b), (b, a)] {
            if let Some(k) = self.f32_value(k)
                && (if op_code == FMAX { k <= 0.0 } else { k >= 1.0 })
                && self.is_unit_interval(v, 3)
            {
                return Some(v);
            }
        }
        let other_code = if op_code == FMAX { FMIN } else { FMAX };
        // `FMin(FMax(x, k1), k2)` / `FMax(FMin(x, k1), k2)`:
        // - If `k1 == 0.0, k2 == 1.0` (or `1.0, 0.0`): fold to `Saturate(x)`!
        // - If `FMin(FMax(x, k1), k2)` with `k2 <= k1`: always `k2`!
        // - If `FMax(FMin(x, k1), k2)` with `k2 >= k1`: always `k2`!
        for (inner_v, outer_k_v) in [(a, b), (b, a)] {
            if let Some(k2) = self.float_k(outer_k_v)
                && k2.is_finite()
                && let Some((ia, ib)) = self.bin_f32(inner_v, other_code)
            {
                for (x, inner_k_v) in [(ia, ib), (ib, ia)] {
                    if let Some(k1) = self.float_k(inner_k_v)
                        && k1.is_finite()
                    {
                        if (op_code == FMIN && k1 == 0.0 && k2 == 1.0)
                            || (op_code == FMAX && k1 == 1.0 && k2 == 0.0)
                        {
                            let f32t = self.float();
                            let i32t = self.int(32);
                            let sig = self.func_ty(f32t, vec![i32t, f32t]);
                            let V::Func(uf) =
                                self.function("dx.op.unary.f32", sig, Some(Attr::ReadNone), false)
                            else {
                                unreachable!()
                            };
                            let k7 = self.i32(7);
                            self.insts[i as usize].op = Op::Call(uf, vec![k7, x]);
                            *changed = true;
                            return None;
                        }
                        if (op_code == FMIN && k2 <= k1) || (op_code == FMAX && k2 >= k1) {
                            return Some(self.f32(k2.to_bits()));
                        }
                    }
                }
            }
        }
        // GCN `v_med3_f32(x, lo, hi)` with constant bounds `lo <= hi`:
        // `FMax(FMin(x, lo), FMin(FMax(x, lo), hi))` -> `FMin(FMax(x, lo), hi)`
        // and dual `FMin(FMax(x, hi), FMax(FMin(x, hi), lo))` -> `FMax(FMin(x, hi), lo)`.
        for (clamp_side, inner_side) in [(b, a), (a, b)] {
            if let Some((ca, cb)) = self.bin_f32(clamp_side, other_code)
                && let Some((pa, pb)) = self.bin_f32(inner_side, other_code)
            {
                for (mx_v, k2_v) in [(ca, cb), (cb, ca)] {
                    if let Some(k2) = self.float_k(k2_v)
                        && k2.is_finite()
                        && let Some((ma, mb)) = self.bin_f32(mx_v, op_code)
                    {
                        for (x1, k1_v) in [(ma, mb), (mb, ma)] {
                            if let Some(k1) = self.float_k(k1_v)
                                && k1.is_finite()
                                && ((op_code == FMAX && k1 <= k2) || (op_code == FMIN && k1 >= k2))
                            {
                                let matches_p = (pa == x1 && self.float_k(pb) == Some(k1))
                                    || (pb == x1 && self.float_k(pa) == Some(k1));
                                if matches_p {
                                    return Some(clamp_side);
                                }
                            }
                        }
                    }
                }
            }
        }
        // Also catch the post-saturate form of `v_med3_f32(x, 0.0, 1.0)`:
        // `FMax(FMin(x, k), Saturate(x))` with `k <= 0.0` -> `Saturate(x)`
        // `FMin(FMax(x, k), Saturate(x))` with `k >= 1.0` -> `Saturate(x)`
        for (sat_side, inner_side) in [(b, a), (a, b)] {
            if let Some(sx) = self.unary_float_arg(sat_side, 7)
                && let Some((pa, pb)) = self.bin_f32(inner_side, other_code)
            {
                let matches_bound = [(pa, pb), (pb, pa)].into_iter().any(|(px, pk)| {
                    px == sx
                        && self.float_k(pk).is_some_and(|k| {
                            k.is_finite()
                                && ((op_code == FMAX && k <= 0.0) || (op_code == FMIN && k >= 1.0))
                        })
                });
                if matches_bound {
                    return Some(sat_side);
                }
            }
        }
        // Two with constants one after the other are one with the constants'
        // own maximum or minimum, zeros of either sign among them.
        for (nested, outer_k_v) in [(a, b), (b, a)] {
            if let Some(k2) = self.float_k(outer_k_v)
                && k2.is_finite()
                && let Some((ia, ib)) = self.bin_f32(nested, op_code)
            {
                for (inner_x, inner_k_v) in [(ia, ib), (ib, ia)] {
                    if let Some(k1) = self.float_k(inner_k_v)
                        && k1.is_finite()
                    {
                        let merged_k = if op_code == FMAX {
                            k1.max(k2)
                        } else {
                            k1.min(k2)
                        };
                        let kv = self.f32(merged_k.to_bits());
                        if let Op::Call(_, ref mut mut_args) = self.insts[i as usize].op {
                            mut_args[1] = inner_x;
                            mut_args[2] = kv;
                            *changed = true;
                        }
                        return None;
                    }
                }
            }
        }
        None
    }

    /// [`Self::simplify_fast`] for the multiply-add `i`, `a * b + c`.
    fn fast_fmad(&mut self, i: u32, a: V, b: V, c: V, changed: &mut bool) -> Option<V> {
        let fa = self.f32_value(a).filter(|x| x.is_finite());
        let fb = self.f32_value(b).filter(|x| x.is_finite());
        let fc = self.f32_value(c).filter(|x| x.is_finite());
        if let (Some(x), Some(y), Some(z)) = (fa, fb, fc) {
            let r = x * y + z;
            if r.is_finite() {
                return Some(self.f32(r.to_bits()));
            }
        }
        if fa == Some(0.0) || fb == Some(0.0) {
            return Some(c);
        }
        if fa == Some(1.0) {
            self.insts[i as usize].op = Op::Bin(Bin::Add, b, c);
            *changed = true;
            return None;
        }
        if fb == Some(1.0) {
            self.insts[i as usize].op = Op::Bin(Bin::Add, a, c);
            *changed = true;
            return None;
        }
        if fc == Some(0.0) {
            self.insts[i as usize].op = Op::Bin(Bin::Mul, a, b);
            *changed = true;
            return None;
        }
        // Fold sign negations into constants or cancel double negation:
        // `FMad(-a, -b, c) -> FMad(a, b, c)`
        // `FMad(-a, k, c) -> FMad(a, -k, c)`
        let operands = if let (Some(na), Some(nb)) = (self.negated_float(a), self.negated_float(b))
        {
            Some((na, nb))
        } else if let (Some(na), Some(kb)) = (self.negated_float(a), fb) {
            Some((na, self.f32((-kb).to_bits())))
        } else if let (Some(ka), Some(nb)) = (fa, self.negated_float(b)) {
            Some((self.f32((-ka).to_bits()), nb))
        } else {
            None
        };
        if let Some((x, y)) = operands
            && let Op::Call(_, ref mut mut_args) = self.insts[i as usize].op
        {
            mut_args[1] = x;
            mut_args[2] = y;
            *changed = true;
        }
        None
    }

    /// [`Self::simplify_fast`] for `i`, the call of `dx.op.unary.f32` (`f`)
    /// with `opcode` on `a`: a clamp to [0, 1] and an absolute value.
    fn fast_unary(&mut self, i: u32, f: u32, opcode: V, a: V, changed: &mut bool) -> Option<V> {
        match self.int_value(opcode) {
            Some(7) => {
                if let Some(x) = self.f32_value(a).filter(|v| v.is_finite()) {
                    return Some(self.f32(x.clamp(0.0, 1.0).to_bits()));
                }
                if self.unary_float_arg(a, 7).is_some() {
                    return Some(a);
                }
                if let Some((x, y)) = self.bin_f32(a, FMAX) {
                    for (v, lower) in [(x, y), (y, x)] {
                        if self.f32_value(lower).is_some_and(|k| k <= 0.0) {
                            self.insts[i as usize].op = Op::Call(f, vec![opcode, v]);
                            *changed = true;
                            break;
                        }
                    }
                }
                None
            }
            Some(6) => {
                if let Some(x) = self.f32_value(a).filter(|v| v.is_finite()) {
                    return Some(self.f32(x.abs().to_bits()));
                }
                if self.unary_float_arg(a, 6).is_some() {
                    return Some(a);
                }
                if let Some(v) = self.negated_float(a) {
                    self.insts[i as usize].op = Op::Call(f, vec![opcode, v]);
                    *changed = true;
                }
                None
            }
            _ => None,
        }
    }

    /// For a float that is a number and not an infinity whatever the program
    /// reads: a power of two its magnitude does not pass.
    pub(crate) fn bounded(&self, v: V, depth: u32) -> Option<f32> {
        if let Some(k) = self.float_k(v) {
            return k.is_finite().then(|| k.abs().max(1e-30).log2().ceil());
        }
        let V::Inst(i) = v else { return None };
        let depth = depth.checked_sub(1)?;
        let of = |v: V| self.bounded(v, depth);
        // (A power that overflows, or might with rounding, is no bound.)
        let held = |b: f32| (b < 126.0).then_some(b);
        match &self.insts[i as usize].op {
            Op::Cast(Cast::UiToFp | Cast::SiToFp, _) => Some(32.0),
            Op::Cast(Cast::Bitcast, x) => match *x {
                V::Inst(j) => match self.insts[j as usize].op {
                    Op::Cast(Cast::Bitcast, y) if self.type_of(y) == self.type_of(v) => of(y),
                    _ => None,
                },
                _ => None,
            },
            Op::Bin(Bin::Mul, a, b) => held(of(*a)? + of(*b)?),
            Op::Bin(Bin::Add | Bin::Sub, a, b) => held(of(*a)?.max(of(*b)?) + 1.0),
            Op::Bin(Bin::SDiv, a, b)
                if matches!(
                    self.types[self.insts[i as usize].ty.0 as usize],
                    TypeDef::Float
                ) =>
            {
                let eps = self.min_positive_bound(*b, depth)?;
                held(of(*a)? - eps.max(1e-30).log2().floor())
            }
            Op::Select(_, a, b) => Some(of(*a)?.max(of(*b)?)),
            Op::Phi(incoming) if !incoming.is_empty() && incoming.len() <= 4 => {
                let mut max = f32::NEG_INFINITY;
                for &(x, _) in incoming {
                    max = max.max(of(x)?);
                }
                Some(max)
            }
            Op::Call(_, args) => {
                let (_, code) = self.int_k(*args.first()?)?;
                match (code, &args[1..]) {
                    // Saturated, a fraction, a cosine or sine (of a number).
                    (7, [_]) => Some(0.0),
                    (6, [x]) => of(*x),
                    (22 | 12 | 13, [x]) => of(*x).map(|_| 0.0),
                    (21, [x]) if self.is_nonpos_not_nan(*x, depth) => Some(0.0),
                    (21, [x]) => of(*x).filter(|&b| b <= 6.0).map(|_| 64.0),
                    (23, [x]) => {
                        let eps = self.min_positive_bound(*x, depth)?;
                        let hi = of(*x)?;
                        let lo_mag = (-eps.max(1e-30).log2()).abs();
                        held(lo_mag.max(hi).max(1.0).log2().ceil())
                    }
                    (24, [x]) if self.is_nonneg_not_nan(*x, depth) => Some((of(*x)? * 0.5).ceil()),
                    (25, [x]) => {
                        let eps = self.min_positive_bound(*x, depth)?;
                        held((-0.5 * eps.max(1e-30).log2()).ceil())
                    }
                    (26..=29, [x]) => held(of(*x)? + 1.0),
                    (35 | 36, [a, b]) => match (of(*a), of(*b)) {
                        (Some(x), Some(y)) => Some(x.max(y)),
                        _ => {
                            for &(cand, other_v) in &[(*a, *b), (*b, *a)] {
                                if let Some(k) = self.float_k(other_v).filter(|k| k.is_finite()) {
                                    let ok = (code == 36 && self.is_nonneg_not_nan(cand, depth))
                                        || (code == 35 && self.is_nonpos_not_nan(cand, depth));
                                    if ok {
                                        return Some(k.abs().max(1e-30).log2().ceil());
                                    }
                                }
                            }
                            let other = if code == 35 { 36 } else { 35 };
                            let (inner, k) = if self.float_k(*b).is_some() {
                                (*a, *b)
                            } else {
                                (*b, *a)
                            };
                            let k = self.float_k(k).and_then(|_| of(k))?;
                            let V::Inst(j) = inner else { return None };
                            let Op::Call(_, inner) = &self.insts[j as usize].op else {
                                return None;
                            };
                            let (_, code) = self.int_k(*inner.first()?)?;
                            let low = inner[1..].iter().find(|x| self.float_k(**x).is_some())?;
                            (code == other).then_some(())?;
                            Some(k.max(of(*low)?))
                        }
                    },
                    (46, [a, b, c]) => held((of(*a)? + of(*b)?).max(of(*c)?) + 1.0),
                    (54, [a0, a1, b0, b1]) => {
                        let m = (of(*a0)? + of(*b0)?).max(of(*a1)? + of(*b1)?);
                        held(m + 1.0)
                    }
                    (55, [a0, a1, a2, b0, b1, b2]) => {
                        let m = (of(*a0)? + of(*b0)?)
                            .max(of(*a1)? + of(*b1)?)
                            .max(of(*a2)? + of(*b2)?);
                        held(m + 2.0)
                    }
                    (56, [a0, a1, a2, a3, b0, b1, b2, b3]) => {
                        let m = (of(*a0)? + of(*b0)?)
                            .max(of(*a1)? + of(*b1)?)
                            .max(of(*a2)? + of(*b2)?)
                            .max(of(*a3)? + of(*b3)?);
                        held(m + 2.0)
                    }
                    // Another lane's copy of a value is no larger than the value.
                    (118, [x]) => of(*x),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Proves float `v` can never be `±0.0` (so `fcmp oeq v, 0.0` is always false).
    pub(crate) fn is_provably_nonzero_float(&self, v: V, depth: u32) -> bool {
        if let Some(x) = self.f32_value(v) {
            return x.is_finite() && x != 0.0;
        }
        if self.min_positive_bound(v, depth).is_some() {
            return true;
        }
        if self
            .float_bounds(v, depth)
            .is_some_and(|(lo, hi)| lo > 0.0 || hi < 0.0)
        {
            return true;
        }
        let V::Inst(idx) = v else { return false };
        let Some(next) = depth.checked_sub(1) else {
            return false;
        };
        let inst = &self.insts[idx as usize];
        match &inst.op {
            Op::Select(_, t, f) => {
                self.is_provably_nonzero_float(*t, next) && self.is_provably_nonzero_float(*f, next)
            }
            Op::Bin(Bin::Sub, a, b)
                if matches!(self.types[inst.ty.0 as usize], TypeDef::Float)
                    && self.f32_value(*a) == Some(0.0) =>
            {
                self.is_provably_nonzero_float(*b, next)
            }
            Op::Call(f, args)
                if self.funcs[*f as usize].name == "dx.op.binary.f32"
                    && args.first().and_then(|&op| self.int_value(op)) == Some(36) =>
            {
                args.get(1)
                    .and_then(|&a| self.f32_value(a))
                    .is_some_and(|k| k.is_finite() && k < 0.0)
                    || args
                        .get(2)
                        .and_then(|&b| self.f32_value(b))
                        .is_some_and(|k| k.is_finite() && k < 0.0)
            }
            _ => false,
        }
    }

    fn negated_float(&self, v: V) -> Option<V> {
        let &Op::Bin(Bin::Sub, zero, x) = self.op_of(v)? else {
            return None;
        };
        (self.f32_value(zero) == Some(0.0)).then_some(x)
    }

    fn rounded_half_source(&self, v: V) -> Option<V> {
        self.unary_arg(v, "dx.op.legacyF32ToF16", 130)
    }

    /// The widening conversion consumes only the low half of its operand.
    fn widened_half_source(&self, bits: V) -> Option<V> {
        let bits = self.and_mask(bits, 0xffff).unwrap_or(bits);
        if let Some(&Op::Bin(Bin::LShr, packed, shift)) = self.op_of(bits)
            && self.int_value(shift) == Some(16)
        {
            let high = |v| match self.op_of(v) {
                Some(&Op::Bin(Bin::Shl, x, n)) if self.int_value(n) == Some(16) => {
                    self.rounded_half_source(x)
                }
                _ => None,
            };
            return match self.op_of(packed) {
                Some(&Op::Bin(Bin::Or, a, b)) => [(a, b), (b, a)].into_iter().find_map(|(a, b)| {
                    (self.unsigned_max(b, 32, 6) <= 0xffff)
                        .then(|| high(a))
                        .flatten()
                }),
                _ => high(packed),
            };
        }
        if let Some(&Op::Bin(Bin::Or, a, b)) = self.op_of(bits) {
            return [(a, b), (b, a)].into_iter().find_map(|(a, b)| {
                self.rounded_half_source(a)
                    .filter(|_| self.low_bits_zero(b, 16, 6))
            });
        }
        self.rounded_half_source(bits)
    }

    fn unary_float_arg(&self, v: V, opcode: i64) -> Option<V> {
        let &[code, x] = self.call_args(v, "dx.op.unary.f32")? else {
            return None;
        };
        (self.int_value(code) == Some(opcode)).then_some(x)
    }

    /// True if `v` is provably in `[0.0, 1.0]` (saturate, unit constant, select/phi of unit values).
    fn is_unit_interval(&self, v: V, depth: u32) -> bool {
        if let Some(k) = self.f32_value(v) {
            return (0.0..=1.0).contains(&k);
        }
        if self.unary_float_arg(v, 7).is_some() {
            return true;
        }
        if depth == 0 {
            return false;
        }
        match self.op_of(v) {
            Some(&Op::Select(_, a, b)) => {
                self.is_unit_interval(a, depth - 1) && self.is_unit_interval(b, depth - 1)
            }
            Some(Op::Phi(inc)) if !inc.is_empty() && inc.len() <= 4 => inc
                .iter()
                .all(|&(x, _)| self.is_unit_interval(x, depth - 1)),
            _ => false,
        }
    }

    fn collect_finite_square_terms(&self, v: V, terms: &mut Vec<V>, depth: u32) -> bool {
        if depth == 0 {
            return false;
        }
        if let Some(k) = self.f32_value(v) {
            return k == 0.0;
        }
        let V::Inst(idx) = v else { return false };
        match &self.insts[idx as usize].op {
            Op::Bin(Bin::Mul, a, b)
                if *a == *b
                    && matches!(
                        self.types[self.insts[idx as usize].ty.0 as usize],
                        TypeDef::Float
                    )
                    && !self.may_be_non_finite(*a, 4) =>
            {
                if !terms.contains(a) {
                    terms.push(*a);
                }
                true
            }
            Op::Bin(Bin::Add, a, b)
                if matches!(
                    self.types[self.insts[idx as usize].ty.0 as usize],
                    TypeDef::Float
                ) =>
            {
                self.collect_finite_square_terms(*a, terms, depth - 1)
                    && self.collect_finite_square_terms(*b, terms, depth - 1)
            }
            Op::Call(f, args)
                if self.funcs[*f as usize].name == "dx.op.tertiary.f32"
                    && args.first().and_then(|&op| self.int_value(op)) == Some(46) =>
            {
                let [_, a, b, c] = args.as_slice() else {
                    return false;
                };
                if a == b && !self.may_be_non_finite(*a, 4) {
                    if !terms.contains(a) {
                        terms.push(*a);
                    }
                    self.collect_finite_square_terms(*c, terms, depth - 1)
                } else {
                    false
                }
            }
            Op::Call(f, args)
                if matches!(
                    self.funcs[*f as usize].name.as_str(),
                    "dx.op.dot2.f32" | "dx.op.dot3.f32" | "dx.op.dot4.f32"
                ) =>
            {
                let n = (args.len().saturating_sub(1)) / 2;
                if n >= 2 && args.len() == 1 + 2 * n {
                    let mut ok = true;
                    for k in 0..n {
                        let a = args[1 + k];
                        let b = args[1 + n + k];
                        if a != b || self.may_be_non_finite(a, 4) {
                            ok = false;
                            break;
                        }
                        if !terms.contains(&a) {
                            terms.push(a);
                        }
                    }
                    ok
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    fn zero_when_terms_zero(&self, v: V, dot: V, terms: &[V], depth: u32) -> bool {
        if v == dot || terms.contains(&v) {
            return true;
        }
        if depth == 0 {
            return false;
        }
        let V::Inst(idx) = v else { return false };
        match &self.insts[idx as usize].op {
            Op::Bin(Bin::Sub, a, b)
                if matches!(
                    self.types[self.insts[idx as usize].ty.0 as usize],
                    TypeDef::Float
                ) && self.f32_value(*a) == Some(0.0) =>
            {
                self.zero_when_terms_zero(*b, dot, terms, depth - 1)
            }
            Op::Bin(Bin::Mul, a, b)
                if matches!(
                    self.types[self.insts[idx as usize].ty.0 as usize],
                    TypeDef::Float
                ) =>
            {
                (self.f32_value(*a).is_some_and(f32::is_finite)
                    && self.zero_when_terms_zero(*b, dot, terms, depth - 1))
                    || (self.f32_value(*b).is_some_and(f32::is_finite)
                        && self.zero_when_terms_zero(*a, dot, terms, depth - 1))
            }
            Op::Call(f, args)
                if self.funcs[*f as usize].name == "dx.op.unary.f32"
                    && args.first().and_then(|&op| self.int_value(op)) == Some(6) =>
            {
                args.get(1)
                    .is_some_and(|&x| self.zero_when_terms_zero(x, dot, terms, depth - 1))
            }
            _ => false,
        }
    }

    /// The legacy products ([`super::MUL`]) that are the plain product by
    /// what bounds their factors, a root's reciprocal held off infinity
    /// where every use multiplies it by what is zero with its operand, and
    /// the tests such a product no longer needs.
    ///
    /// What stays exact for [`super::MUL`] stays exact here: the instructions
    /// a position, a depth or a float class test is computed from
    /// ([`Self::strict_fp_cone`], and the class tests' inputs as
    /// [`Self::relax_class_products`] has them). Vodka keeps the outputs'
    /// cone alone here, which gives back to the class tests the products its
    /// `CLASS_CONE_MUL` kept from them.
    pub(super) fn simplify_legacy_muls(&mut self) -> bool {
        if crate::emit::shader_opt() & super::MUL == 0 {
            return false;
        }
        let reached = self.reached();
        let mut protected = self.strict_fp_cone();
        let inputs = self.class_inputs.clone();
        self.backward_cone(&inputs, &mut protected);

        let mut rsqrt_changed = false;
        let mut users_of: Vec<Vec<u32>> = vec![Vec::new(); self.insts.len()];
        let mut cond_used: Vec<bool> = vec![false; self.insts.len()];
        for (b, blk) in self.blocks.iter().enumerate() {
            if !reached[b] {
                continue;
            }
            for &id in blk.phis.iter().chain(&blk.body) {
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(u) = v {
                        users_of[u as usize].push(id);
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(u), _, _)) = blk.term {
                cond_used[u as usize] = true;
            }
        }
        let mut clamp_sites: Vec<(usize, u32, V)> = Vec::new();
        for (b, blk) in self.blocks.iter().enumerate() {
            if !reached[b] {
                continue;
            }
            for &r_id in &blk.body {
                if protected[r_id as usize] || cond_used[r_id as usize] {
                    continue;
                }
                let Some(dot) = self.unary_arg(V::Inst(r_id), "dx.op.unary.f32", 25) else {
                    continue;
                };
                if self.min_positive_bound(dot, 4).is_some() {
                    continue;
                }
                let mut terms: Vec<V> = Vec::new();
                if !self.collect_finite_square_terms(dot, &mut terms, 6) || terms.is_empty() {
                    continue;
                }
                let r_users = &users_of[r_id as usize];
                if r_users.is_empty() {
                    continue;
                }
                let mut has_mul = false;
                let all_safe = r_users.iter().all(|&uid| {
                    if protected[uid as usize] {
                        return false;
                    }
                    match self.insts[uid as usize].op {
                        Op::Bin(Bin::Mul, ma, mb) => {
                            let other = if ma == V::Inst(r_id) {
                                mb
                            } else if mb == V::Inst(r_id) {
                                ma
                            } else {
                                return false;
                            };
                            has_mul = true;
                            self.zero_when_terms_zero(other, dot, &terms, 3)
                        }
                        Op::Cmp(pred::OEQ, ca, cb) => {
                            (ca == V::Inst(r_id) && self.f32_value(cb) == Some(0.0))
                                || (cb == V::Inst(r_id) && self.f32_value(ca) == Some(0.0))
                        }
                        _ => false,
                    }
                });
                if has_mul && all_safe {
                    clamp_sites.push((b, r_id, dot));
                }
            }
        }
        if !clamp_sites.is_empty() {
            let f32t = self.float();
            let i32t = self.int(32);
            let sig = self.func_ty(f32t, vec![i32t, f32t, f32t]);
            let V::Func(f_bin) =
                self.function("dx.op.binary.f32", sig, Some(Attr::ReadNone), false)
            else {
                unreachable!()
            };
            let op_fmax = self.i32(35);
            let flt_min = self.f32(f32::MIN_POSITIVE.to_bits());
            let mut by_block: HashMap<usize, Vec<(u32, u32)>> = HashMap::new();
            for (b, r_id, dot) in clamp_sites {
                let clamp_id = self.insts.len() as u32;
                self.insts.push(Inst {
                    ty: f32t,
                    op: Op::Call(f_bin, vec![op_fmax, dot, flt_min]),
                });
                protected.push(false);
                if let Op::Call(_, ref mut args) = self.insts[r_id as usize].op {
                    args[1] = V::Inst(clamp_id);
                }
                by_block.entry(b).or_default().push((r_id, clamp_id));
                rsqrt_changed = true;
            }
            for (b, pairs) in by_block {
                let mut new_body = Vec::with_capacity(self.blocks[b].body.len() + pairs.len());
                for &id in &self.blocks[b].body {
                    for &(r_id, clamp_id) in &pairs {
                        if r_id == id {
                            new_body.push(clamp_id);
                        }
                    }
                    new_body.push(id);
                }
                self.blocks[b].body = new_body;
            }
        }

        let match_oeq_zero = |m: &Module, v: V| -> Option<V> {
            let &Op::Cmp(pred::OEQ, x, y) = m.op_of(v)? else {
                return None;
            };
            if m.f32_value(y).map(f32::to_bits) == Some(0) {
                Some(x)
            } else if m.f32_value(x).map(f32::to_bits) == Some(0) {
                Some(y)
            } else {
                None
            }
        };

        let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
        let mut changed = false;
        let mut any_repl = false;
        for b in 0..self.blocks.len() {
            if !reached[b] {
                continue;
            }
            for pos in 0..self.blocks[b].body.len() {
                let i = self.blocks[b].body[pos];
                if protected[i as usize] {
                    continue;
                }
                let Op::Select(cond, zero, prod) = self.insts[i as usize].op else {
                    continue;
                };
                if self.f32_value(zero).map(f32::to_bits) != Some(0) {
                    continue;
                }
                let Some(&Op::Bin(Bin::Mul, a, b_op)) = self.op_of(prod) else {
                    continue;
                };
                let bdepth = 8;
                let a_fin = self.bounded(a, bdepth).is_some() || !self.may_be_non_finite(a, 4);
                let b_fin =
                    self.bounded(b_op, bdepth).is_some() || !self.may_be_non_finite(b_op, 4);

                if let Some(&Op::Bin(Bin::Or, c1, c2)) = self.op_of(cond)
                    && let (Some(x1), Some(x2)) =
                        (match_oeq_zero(self, c1), match_oeq_zero(self, c2))
                    && ((x1 == a && x2 == b_op) || (x1 == b_op && x2 == a))
                {
                    let (c_a, c_b) = if x1 == a { (c1, c2) } else { (c2, c1) };
                    if a == b_op || (a_fin && b_fin) {
                        repl[i as usize] = Some(prod);
                        any_repl = true;
                        changed = true;
                    } else if a_fin {
                        if self.is_provably_nonzero_float(a, 4) {
                            repl[i as usize] = Some(prod);
                            any_repl = true;
                        } else {
                            self.insts[i as usize].op = Op::Select(c_a, zero, prod);
                        }
                        changed = true;
                    } else if b_fin {
                        if self.is_provably_nonzero_float(b_op, 4) {
                            repl[i as usize] = Some(prod);
                            any_repl = true;
                        } else {
                            self.insts[i as usize].op = Op::Select(c_b, zero, prod);
                        }
                        changed = true;
                    }
                    continue;
                }

                if let Some(x) = match_oeq_zero(self, cond)
                    && (x == a || x == b_op)
                {
                    let other_fin = if x == a { b_fin } else { a_fin };
                    if a == b_op || other_fin || self.is_provably_nonzero_float(x, 4) {
                        repl[i as usize] = Some(prod);
                        any_repl = true;
                        changed = true;
                    }
                }
            }
        }
        if any_repl {
            for blk in &mut self.blocks {
                blk.body.retain(|&i| repl[i as usize].is_none());
            }
            self.rewrite_values(&repl);
        }
        changed || rsqrt_changed
    }

    pub(super) fn simplify_nextgen_idioms(&mut self) -> bool {
        let reached = self.reached();
        let mut protected = vec![false; self.insts.len()];
        if !self.strict_outputs.is_empty() {
            let mut seeds: Vec<V> = Vec::new();
            for (b, blk) in self.blocks.iter().enumerate() {
                if !reached[b] {
                    continue;
                }
                for &i in &blk.body {
                    if let Op::Call(f, args) = &self.insts[i as usize].op {
                        let name = self.funcs[*f as usize].name.as_str();
                        if (name.starts_with("dx.op.storeOutput.")
                            || name.starts_with("dx.op.storeVertexOutput."))
                            && let Some(&sig_v) = args.get(1)
                            && let Some(sig_id) = self.int_value(sig_v)
                            && u32::try_from(sig_id)
                                .ok()
                                .is_some_and(|id| self.strict_outputs.contains(&id))
                            && let Some(&val) = args.get(4)
                        {
                            seeds.push(val);
                        }
                    }
                }
            }
            self.backward_cone(&seeds, &mut protected);
        }

        let mut repl: Vec<Option<V>> = vec![None; self.insts.len()];
        let mut any = false;
        let mut mutated = false;
        for b in 0..self.blocks.len() {
            if !reached[b] {
                continue;
            }
            for pos in 0..self.blocks[b].body.len() {
                let id = self.blocks[b].body[pos];
                let op = self.insts[id as usize].op.clone();
                match op {
                    Op::Select(_, a, b) if a == b => {
                        repl[id as usize] = Some(a);
                        any = true;
                    }
                    Op::Cmp(pred::NE, x, y) => {
                        let sel = if self.int_k(y).is_some_and(|(_, k)| k == 0) {
                            Some(x)
                        } else if self.int_k(x).is_some_and(|(_, k)| k == 0) {
                            Some(y)
                        } else {
                            None
                        };
                        if let Some(s) = sel
                            && let Some(&Op::Select(c, t, f)) = self.op_of(s)
                            && self.int_k(t).is_some_and(|(_, k)| k != 0)
                            && self.int_k(f).is_some_and(|(_, k)| k == 0)
                        {
                            repl[id as usize] = Some(c);
                            any = true;
                        }
                    }
                    Op::Cmp(pred::EQ, x, y) => {
                        let sel = if self.int_k(y).is_some_and(|(_, k)| k == 0) {
                            Some(x)
                        } else if self.int_k(x).is_some_and(|(_, k)| k == 0) {
                            Some(y)
                        } else {
                            None
                        };
                        if let Some(s) = sel
                            && let Some(&Op::Select(c, t, f)) = self.op_of(s)
                            && self.int_k(t).is_some_and(|(_, k)| k == 0)
                            && self.int_k(f).is_some_and(|(_, k)| k != 0)
                        {
                            repl[id as usize] = Some(c);
                            any = true;
                        }
                    }
                    Op::Call(f, args) => {
                        let name = self.funcs[f as usize].name.as_str();
                        let code = args.first().and_then(|&v| self.int_k(v)).map(|(_, k)| k);
                        match (name, code, args.as_slice()) {
                            ("dx.op.unary.f32", Some(7), [_, inner]) => {
                                if self.unary_arg(*inner, "dx.op.unary.f32", 7).is_some() {
                                    repl[id as usize] = Some(*inner);
                                    any = true;
                                }
                            }
                            ("dx.op.unary.f32", Some(6), [_, inner]) => {
                                if self.unary_arg(*inner, "dx.op.unary.f32", 6).is_some()
                                    || self.unary_arg(*inner, "dx.op.unary.f32", 7).is_some()
                                {
                                    repl[id as usize] = Some(*inner);
                                    any = true;
                                }
                            }
                            ("dx.op.binary.f32", Some(35 | 36), [_, a, b]) if a == b => {
                                repl[id as usize] = Some(*a);
                                any = true;
                            }
                            ("dx.op.binary.i32", Some(op_k @ (39 | 40)), [_, a, b]) => {
                                let pair = if let Some((32, c2)) = self.int_k(*b) {
                                    Some((*a, c2 as u32))
                                } else if let Some((32, c2)) = self.int_k(*a) {
                                    Some((*b, c2 as u32))
                                } else {
                                    None
                                };
                                if let Some((inner, c2)) = pair
                                    && let Some((ia, ib)) = self
                                        .op_of(inner)
                                        .and_then(|o| self.binary_i32_operands(o, op_k as i64))
                                {
                                    let inner_pair = if let Some((32, c1)) = self.int_k(ib) {
                                        Some((ia, c1 as u32))
                                    } else if let Some((32, c1)) = self.int_k(ia) {
                                        Some((ib, c1 as u32))
                                    } else {
                                        None
                                    };
                                    if let Some((x, c1)) = inner_pair {
                                        let combined =
                                            if op_k == 40 { c1.min(c2) } else { c1.max(c2) };
                                        if combined == c1 {
                                            repl[id as usize] = Some(inner);
                                            any = true;
                                        } else {
                                            let c_val = self.i32(combined);
                                            if let Op::Call(_, ref mut cargs) =
                                                self.insts[id as usize].op
                                            {
                                                cargs[1] = x;
                                                cargs[2] = c_val;
                                                mutated = true;
                                            }
                                        }
                                    }
                                }
                            }
                            ("dx.op.tertiary.f32", Some(46), [_, a, b, c])
                                if self.fast_fp && !protected[id as usize] =>
                            {
                                let a_zero = self.f32_value(*a).map(f32::to_bits) == Some(0);
                                let b_zero = self.f32_value(*b).map(f32::to_bits) == Some(0);
                                if (a_zero && self.bounded(*b, 6).is_some())
                                    || (b_zero && self.bounded(*a, 6).is_some())
                                {
                                    repl[id as usize] = Some(*c);
                                    any = true;
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
        }
        if any {
            for blk in &mut self.blocks {
                blk.body.retain(|&i| repl[i as usize].is_none());
            }
            self.rewrite_values(&repl);
        }
        any || mutated
    }

    /// Contracts single-use, same-block `fmul` + `fadd` (and `fmul` + `fsub` with
    /// a finite constant) into `dx.op.tertiary.f32(FMad)` ONLY for instructions
    /// outside [`Module::strict_fp_insts`], preserving 100% bit-exact `SV_Position`
    /// and `SV_Depth` invariance.
    pub(super) fn contract_non_strict_fmad(&mut self) {
        let strict_fp = self.strict_fp_insts();
        let reached = self.reached();
        let mut uses = vec![0u32; self.insts.len()];
        let mut def_block = vec![usize::MAX; self.insts.len()];
        for (b, blk) in self.blocks.iter().enumerate() {
            if !reached[b] {
                continue;
            }
            for &p in &blk.phis {
                def_block[p as usize] = b;
            }
            for &id in &blk.body {
                def_block[id as usize] = b;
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
        let mut fmad_decl: Option<(u32, V)> = None;
        let num_blocks = self.blocks.len();
        for b in 0..num_blocks {
            if !reached[b] {
                continue;
            }
            for pos in 0..self.blocks[b].body.len() {
                let i = self.blocks[b].body[pos];
                if strict_fp[i as usize]
                    || !matches!(
                        self.types[self.insts[i as usize].ty.0 as usize],
                        TypeDef::Float
                    )
                {
                    continue;
                }
                let fmad_operands = match self.insts[i as usize].op {
                    Op::Bin(Bin::Add, a, b_op) => {
                        let single_mul = |v: V| -> Option<(V, V)> {
                            let V::Inst(mi) = v else { return None };
                            if uses[mi as usize] != 1
                                || def_block[mi as usize] != b
                                || strict_fp[mi as usize]
                            {
                                return None;
                            }
                            match self.insts[mi as usize].op {
                                Op::Bin(Bin::Mul, x, y) => Some((x, y)),
                                _ => None,
                            }
                        };
                        if let Some((x, y)) = single_mul(a) {
                            Some((x, y, b_op))
                        } else if let Some((x, y)) = single_mul(b_op) {
                            Some((x, y, a))
                        } else {
                            None
                        }
                    }
                    Op::Bin(Bin::Sub, a, b_op) => {
                        let single_mul = |v: V| -> Option<(V, V)> {
                            let V::Inst(mi) = v else { return None };
                            if uses[mi as usize] != 1
                                || def_block[mi as usize] != b
                                || strict_fp[mi as usize]
                            {
                                return None;
                            }
                            match self.insts[mi as usize].op {
                                Op::Bin(Bin::Mul, x, y) => Some((x, y)),
                                _ => None,
                            }
                        };
                        if let Some((x, y)) = single_mul(a)
                            && let Some(kb) = self.f32_value(b_op).filter(|v| v.is_finite())
                        {
                            Some((x, y, self.f32((-kb).to_bits())))
                        } else if let Some((x, y)) = single_mul(b_op) {
                            if let Some(kx) = self.f32_value(x).filter(|v| v.is_finite()) {
                                Some((self.f32((-kx).to_bits()), y, a))
                            } else {
                                self.f32_value(y)
                                    .filter(|v| v.is_finite())
                                    .map(|ky| (x, self.f32((-ky).to_bits()), a))
                            }
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some((x, y, z)) = fmad_operands {
                    let (fmad_fn, k46) = *fmad_decl.get_or_insert_with(|| {
                        let f32t = self.float();
                        let i32t = self.int(32);
                        let sig = self.func_ty(f32t, vec![i32t, f32t, f32t, f32t]);
                        let V::Func(f) =
                            self.function("dx.op.tertiary.f32", sig, Some(Attr::ReadNone), false)
                        else {
                            unreachable!()
                        };
                        (f, self.i32(46))
                    });
                    self.insts[i as usize].op = Op::Call(fmad_fn, vec![k46, x, y, z]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{Attr, Bin, Module, Op, Term, V, pred};
    use super::super::tests::{calls, instruction};
    use super::super::{DEAD, FOLD, INT_RANGE};
    use crate::emit::shader::Shader;

    /// What block `b` stores, in order.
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

    // The tests below are vodka's (`bitcode/opt.rs`, by the same names where
    // one is named), with its `allow_fmad_contract` taken as on.

    #[test]
    fn fast_fp_folds_identities_fmad_and_legacy_f16_mask() {
        let mut s = Shader::new(false);
        s.m.set_fast_fp(true);
        let b = s.entry;
        let (f32t, i32t) = (s.t.f32, s.t.i32);
        let ptr_f = s.m.global("x", f32t, 3);
        let x = s.m.load(b, ptr_f);
        let [zero, one, two, four] = [0.0f32, 1.0, 2.0, 4.0].map(|k| s.m.f32(k.to_bits()));
        let add0 = s.m.bin(b, Bin::Add, x, zero);
        let mul1 = s.m.bin(b, Bin::Mul, add0, one);
        let div4 = s.m.bin(b, Bin::SDiv, mul1, four);
        let kfold = s.m.bin(b, Bin::Mul, two, four);
        // FMad(x / 4, 1.0, 8.0) is x / 4 + 8.0.
        let fmad = s.op(
            b,
            "tertiary.f32",
            Attr::ReadNone,
            f32t,
            46,
            &[div4, one, kfold],
        );
        // legacyF32ToF16(f) & 0xFFFF is legacyF32ToF16(f).
        let h = s.op(b, "legacyF32ToF16", Attr::ReadNone, i32t, 130, &[fmad]);
        let mask16 = s.m.i32(0xFFFF);
        let masked = s.m.bin(b, Bin::And, h, mask16);
        let ptr_i = s.m.global("out", i32t, 3);
        s.m.store(b, ptr_f, div4);
        s.m.store(b, ptr_i, masked);
        s.m.terminate(b, Term::Ret);

        s.m.optimise(DEAD | FOLD | INT_RANGE);

        assert!(matches!(
            instruction(&s.m, div4),
            Op::Bin(Bin::Mul, a, c) if *a == x && s.m.f32_value(*c) == Some(0.25)
        ));
        assert!(matches!(
            instruction(&s.m, fmad),
            Op::Bin(Bin::Add, a, c) if *a == div4 && s.m.f32_value(*c) == Some(8.0)
        ));
        assert_eq!(stored(&s.m, b), [div4, h]);
        assert!(s.m.funcs.iter().all(|f| f.name != "dx.op.tertiary.f32"));
    }

    #[test]
    fn f16_round_trip_folds_only_the_widening_use_and_only_with_fast_fp() {
        for fast in [false, true] {
            let mut s = Shader::new(false);
            s.m.set_fast_fp(fast);
            let b = s.entry;
            let float = s.m.global("f", s.t.f32, 3);
            let bits = s.m.global("i", s.t.i32, 3);
            let x = s.m.load(b, float);
            let old = s.m.load(b, bits);
            let half = s.op(b, "legacyF32ToF16", Attr::ReadNone, s.t.i32, 130, &[x]);
            let lo = s.m.i32(0xffff);
            let hi = s.m.i32(0xffff_0000);
            let shift = s.m.i32(16);
            let old_hi = s.m.bin(b, Bin::And, old, hi);
            let packed_lo = s.m.bin(b, Bin::Or, old_hi, half);
            let mask_lo = s.m.bin(b, Bin::And, packed_lo, lo);
            let old_lo = s.m.bin(b, Bin::And, lo, old);
            let new_hi = s.m.bin(b, Bin::Shl, half, shift);
            let packed_hi = s.m.bin(b, Bin::Or, new_hi, old_lo);
            let high = s.m.bin(b, Bin::LShr, packed_hi, shift);
            let unsafe_mix = s.m.bin(b, Bin::Or, old, half);
            let wrong_shift = s.m.i32(15);
            let wrong_high = s.m.bin(b, Bin::LShr, packed_hi, wrong_shift);
            for h in [half, packed_lo, mask_lo, high, unsafe_mix, wrong_high] {
                let widened = s.op(b, "legacyF16ToF32", Attr::ReadNone, s.t.f32, 131, &[h]);
                s.m.store(b, float, widened);
            }
            s.m.store(b, bits, packed_hi);
            s.m.terminate(b, Term::Ret);
            s.m.optimise(FOLD | DEAD | INT_RANGE);
            let kept = calls(&s.m, b, "dx.op.legacyF16ToF32");
            assert_eq!(kept.len(), if fast { 2 } else { 6 });
            let stores = stored(&s.m, b);
            assert_eq!(
                stores.iter().filter(|&&v| v == x).count(),
                if fast { 4 } else { 0 }
            );
        }
    }

    #[test]
    fn fast_float_peep_holes_keep_strict_operations_and_nontrivial_clamps() {
        for fast in [false, true] {
            let mut s = Shader::new(false);
            let b = s.entry;
            s.m.set_fast_fp(fast);
            let ty = s.t.f32;
            let ptr = s.m.global("values", ty, 3);
            let x = s.m.load(b, ptr);
            let zero = s.m.f32(0);
            let negative_zero = s.m.f32(0x8000_0000);
            let negative = s.m.f32((-2f32).to_bits());
            let half = s.m.f32(0.5f32.to_bits());
            let one = s.m.f32(1f32.to_bits());
            let two = s.m.f32(2f32.to_bits());
            let neg = s.m.bin(b, Bin::Sub, negative_zero, x);
            let twice = s.m.bin(b, Bin::Sub, zero, neg);
            let abs = s.op(b, "unary.f32", Attr::ReadNone, ty, 6, &[neg]);
            let abs2 = s.op(b, "unary.f32", Attr::ReadNone, ty, 6, &[abs]);
            let lower = s.op(b, "binary.f32", Attr::ReadNone, ty, 35, &[zero, x]);
            let sat = s.op(b, "unary.f32", Attr::ReadNone, ty, 7, &[lower]);
            let max_zero = s.op(b, "binary.f32", Attr::ReadNone, ty, 35, &[sat, zero]);
            let max_negative = s.op(b, "binary.f32", Attr::ReadNone, ty, 35, &[negative, sat]);
            let min_one = s.op(b, "binary.f32", Attr::ReadNone, ty, 36, &[sat, one]);
            let min_two = s.op(b, "binary.f32", Attr::ReadNone, ty, 36, &[two, sat]);
            let min_half = s.op(b, "binary.f32", Attr::ReadNone, ty, 36, &[sat, half]);
            let original = [
                twice,
                abs2,
                max_zero,
                max_negative,
                min_one,
                min_two,
                min_half,
            ];
            for v in original {
                s.m.store(b, ptr, v);
            }
            s.m.terminate(b, Term::Ret);

            s.m.optimise(FOLD | DEAD);

            let stores = stored(&s.m, b);
            if fast {
                assert_eq!(stores, [x, abs, sat, sat, sat, sat, min_half]);
                assert_eq!(s.m.unary_float_arg(abs, 6), Some(x));
                assert_eq!(s.m.unary_float_arg(sat, 7), Some(x));
            } else {
                assert_eq!(stores, original);
                assert_eq!(s.m.unary_float_arg(abs, 6), Some(neg));
                assert_eq!(s.m.unary_float_arg(sat, 7), Some(lower));
            }
        }
    }

    #[test]
    fn selective_fast_fp_preserves_sv_position_and_contracts_shading() {
        let mut s = Shader::new(false);
        let b = s.entry;
        let f32t = s.t.f32;
        let i8t = s.m.int(8);
        let ptr = s.m.global("in", f32t, 3);
        let [a, x, c] = std::array::from_fn(|_| s.m.load(b, ptr));
        // The position (output 0): its product and sum stay as they are.
        let pos_mul = s.m.bin(b, Bin::Mul, a, x);
        let pos_add = s.m.bin(b, Bin::Add, pos_mul, c);
        // A texture coordinate (output 1): one multiply-add.
        let tex_mul = s.m.bin(b, Bin::Mul, x, c);
        let tex_add = s.m.bin(b, Bin::Add, tex_mul, a);
        let k0 = s.m.i32(0);
        let k1 = s.m.i32(1);
        let c0 = s.m.int_const(i8t, 0);
        let void = s.t.void;
        s.op(
            b,
            "storeOutput.f32",
            Attr::NoUnwind,
            void,
            5,
            &[k0, k0, c0, pos_add],
        );
        s.op(
            b,
            "storeOutput.f32",
            Attr::NoUnwind,
            void,
            5,
            &[k1, k0, c0, tex_add],
        );
        s.m.terminate(b, Term::Ret);

        s.m.set_fast_fp(true);
        s.m.set_strict_outputs(vec![0]);
        s.m.optimise(FOLD | DEAD);

        let strict = s.m.strict_fp_insts();
        let V::Inst(pm) = pos_mul else { unreachable!() };
        let V::Inst(pa) = pos_add else { unreachable!() };
        let V::Inst(ta) = tex_add else { unreachable!() };
        assert!(strict[pm as usize] && strict[pa as usize]);
        assert!(matches!(s.m.insts[pa as usize].op, Op::Bin(Bin::Add, ..)));
        assert!(!strict[ta as usize]);
        assert!(matches!(
            &s.m.insts[ta as usize].op,
            Op::Call(f, args) if s.m.funcs[*f as usize].name == "dx.op.tertiary.f32"
                && s.m.int_value(args[0]) == Some(46)
        ));
    }

    /// A legacy product whose factor comes from an operation that can make
    /// an infinity, held to a bound by its own operand, is the plain product
    /// only with fast float math.
    #[test]
    fn a_legacy_product_of_factors_with_a_bound_is_the_plain_product() {
        for fast in [false, true] {
            let mut s = Shader::new(false);
            let b = s.entry;
            s.m.set_fast_fp(fast);
            let ty = s.t.f32;
            let ptr = s.m.global("values", ty, 3);
            let [l, r] = std::array::from_fn(|_| s.m.load(b, ptr));
            let unit = s.op(b, "unary.f32", Attr::ReadNone, ty, 7, &[l]);
            // 2^x of a clamped x: at most 2.
            let power = s.op(b, "unary.f32", Attr::ReadNone, ty, 21, &[unit]);
            let other = s.op(b, "unary.f32", Attr::ReadNone, ty, 7, &[r]);
            let zero = s.m.f32(0);
            let product = s.m.bin(b, Bin::Mul, power, other);
            let pz = s.m.cmp(b, pred::OEQ, power, zero);
            let oz = s.m.cmp(b, pred::OEQ, other, zero);
            let either = s.m.bin(b, Bin::Or, pz, oz);
            let legacy = s.m.select(b, either, zero, product);
            s.m.store(b, ptr, legacy);
            s.m.terminate(b, Term::Ret);

            s.m.optimise(FOLD | DEAD);

            let expected = if fast { product } else { legacy };
            assert_eq!(stored(&s.m, b), [expected], "fast {fast}");
        }
    }
}
