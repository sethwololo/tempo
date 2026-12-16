//! What a float can be, read from the instructions that make it: its sign,
//! a finite range, a floor above zero, and whether it comes straight from
//! an operation that makes infinities or NaNs. The legacy product
//! ([`super::MUL`]) asks the last one, and, in a program that tests float
//! classes, which of its products such a test or an output that stays exact
//! is computed from.
//!
//! From vodka v0.7.6 (`crates/larp-shader/src/emit/bitcode.rs`:
//! `is_nonneg_not_nan`, `is_nonpos_not_nan`, `float_bounds`,
//! `min_positive_bound`, `may_be_non_finite`, `backward_cone`,
//! `strict_fp_insts` and `strict_fp_cone`, the last two after Arkenoz's
//! vodka pull request #1141; `bitcode/opt.rs`: `relax_class_products`;
//! GPL-3.0-or-later).

use super::super::{Bin, Cast, Module, Op, TypeDef, V, for_each_operand, pred};

impl Module {
    /// Proves `v >= 0.0` (possibly `+Inf`, never negative and never `NaN`).
    pub(crate) fn is_nonneg_not_nan(&self, v: V, depth: u32) -> bool {
        if let Some(x) = self.f32_value(v) {
            return x.is_finite() && x >= 0.0;
        }
        let V::Inst(idx) = v else { return false };
        let Some(next) = depth.checked_sub(1) else {
            return false;
        };
        let inst = &self.insts[idx as usize];
        match &inst.op {
            Op::Cast(Cast::UiToFp, _) => true,
            Op::Bin(Bin::Mul, a, b) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                (*a == *b && !self.may_be_non_finite(*a, next))
                    || (self.is_nonneg_not_nan(*a, next) && self.is_nonneg_not_nan(*b, next))
            }
            Op::Bin(Bin::Add, a, b) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                self.is_nonneg_not_nan(*a, next) && self.is_nonneg_not_nan(*b, next)
            }
            Op::Select(_, t, f) => {
                self.is_nonneg_not_nan(*t, next) && self.is_nonneg_not_nan(*f, next)
            }
            Op::Call(f, args) => {
                let name = self.funcs[*f as usize].name.as_str();
                match (name, args.first().and_then(|&op| self.int_value(op))) {
                    ("dx.op.unary.f32", Some(7)) => true,
                    ("dx.op.unary.f32", Some(6 | 21 | 22)) => args
                        .get(1)
                        .is_some_and(|&a| !self.may_be_non_finite(a, next)),
                    ("dx.op.unary.f32", Some(24 | 25)) => args
                        .get(1)
                        .is_some_and(|&a| self.is_nonneg_not_nan(a, next)),
                    ("dx.op.binary.f32", Some(35)) => {
                        args.get(1)
                            .is_some_and(|&a| self.is_nonneg_not_nan(a, next))
                            || args
                                .get(2)
                                .is_some_and(|&b| self.is_nonneg_not_nan(b, next))
                    }
                    ("dx.op.tertiary.f32", Some(46)) => {
                        if let [_, a, b, c] = args.as_slice() {
                            let prod_nonneg = (*a == *b && !self.may_be_non_finite(*a, next))
                                || (self.is_nonneg_not_nan(*a, next)
                                    && self.is_nonneg_not_nan(*b, next));
                            prod_nonneg && self.is_nonneg_not_nan(*c, next)
                        } else {
                            false
                        }
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// Proves `v <= 0.0` (possibly `-Inf`, never positive and never `NaN`).
    pub(crate) fn is_nonpos_not_nan(&self, v: V, depth: u32) -> bool {
        if let Some(x) = self.f32_value(v) {
            return x.is_finite() && x <= 0.0;
        }
        let V::Inst(idx) = v else { return false };
        let Some(next) = depth.checked_sub(1) else {
            return false;
        };
        let inst = &self.insts[idx as usize];
        match &inst.op {
            Op::Bin(Bin::Sub, a, b)
                if matches!(self.types[inst.ty.0 as usize], TypeDef::Float)
                    && self.f32_value(*a) == Some(0.0) =>
            {
                self.is_nonneg_not_nan(*b, next)
            }
            Op::Bin(Bin::Mul, a, b) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                (self
                    .f32_value(*a)
                    .is_some_and(|k| k.is_finite() && k <= 0.0)
                    && self.is_nonneg_not_nan(*b, next))
                    || (self
                        .f32_value(*b)
                        .is_some_and(|k| k.is_finite() && k <= 0.0)
                        && self.is_nonneg_not_nan(*a, next))
            }
            Op::Select(_, t, f) => {
                self.is_nonpos_not_nan(*t, next) && self.is_nonpos_not_nan(*f, next)
            }
            Op::Call(f, args)
                if self.funcs[*f as usize].name == "dx.op.binary.f32"
                    && args.first().and_then(|&op| self.int_value(op)) == Some(36) =>
            {
                args.get(1)
                    .is_some_and(|&a| self.is_nonpos_not_nan(a, next))
                    || args
                        .get(2)
                        .is_some_and(|&b| self.is_nonpos_not_nan(b, next))
            }
            _ => false,
        }
    }

    /// Conservative guaranteed-finite interval `[lo, hi]` (`lo <= hi`, no NaN,
    /// no ±Inf) for f32 SSA value `v`.
    pub(crate) fn float_bounds(&self, v: V, depth: u32) -> Option<(f32, f32)> {
        if let Some(x) = self.f32_value(v) {
            return x.is_finite().then_some((x, x));
        }
        let V::Inst(idx) = v else { return None };
        let next = depth.checked_sub(1)?;
        let inst = &self.insts[idx as usize];
        let mul_iv = |l1: f32, h1: f32, l2: f32, h2: f32| -> Option<(f32, f32)> {
            let p = [l1 * l2, l1 * h2, h1 * l2, h1 * h2];
            if !p.iter().all(|x| x.is_finite()) {
                return None;
            }
            let lo = p.iter().copied().fold(f32::INFINITY, f32::min);
            let hi = p.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            (lo.is_finite() && hi.is_finite() && lo <= hi).then_some((lo, hi))
        };
        let sq_iv = |l: f32, h: f32| -> Option<(f32, f32)> {
            let a = l * l;
            let b = h * h;
            if !a.is_finite() || !b.is_finite() {
                return None;
            }
            let lo = if l <= 0.0 && h >= 0.0 { 0.0 } else { a.min(b) };
            Some((lo, a.max(b)))
        };
        match &inst.op {
            Op::Bin(Bin::Add, a, b) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                let (l1, h1) = self.float_bounds(*a, next)?;
                let (l2, h2) = self.float_bounds(*b, next)?;
                let (lo, hi) = (l1 + l2, h1 + h2);
                (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
            }
            Op::Bin(Bin::Sub, a, b) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                let (l1, h1) = self.float_bounds(*a, next)?;
                let (l2, h2) = self.float_bounds(*b, next)?;
                let (lo, hi) = (l1 - h2, h1 - l2);
                (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
            }
            Op::Bin(Bin::Mul, a, b) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                if a == b {
                    let (l, h) = self.float_bounds(*a, next)?;
                    sq_iv(l, h)
                } else {
                    let (l1, h1) = self.float_bounds(*a, next)?;
                    let (l2, h2) = self.float_bounds(*b, next)?;
                    mul_iv(l1, h1, l2, h2)
                }
            }
            Op::Cast(Cast::UiToFp, x)
                if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) =>
            {
                let TypeDef::Int(bits) = self.types[self.type_of(*x).0 as usize] else {
                    return None;
                };
                let hi = if bits >= 32 {
                    4_294_967_296.0f32
                } else {
                    ((1u64 << bits) - 1) as f32
                };
                let lo = if let V::Inst(xi) = *x
                    && let Op::Bin(Bin::Or, oa, ob) = self.insts[xi as usize].op
                    && (self.int_k(oa).is_some_and(|(_, k)| k != 0)
                        || self.int_k(ob).is_some_and(|(_, k)| k != 0))
                {
                    1.0f32
                } else {
                    0.0f32
                };
                Some((lo, hi))
            }
            Op::Cast(Cast::SiToFp, x)
                if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) =>
            {
                let TypeDef::Int(bits) = self.types[self.type_of(*x).0 as usize] else {
                    return None;
                };
                let hi = if bits >= 32 {
                    2_147_483_648.0f32
                } else {
                    (1u64 << (bits - 1)) as f32
                };
                Some((-hi, hi))
            }
            Op::Select(_, t, f) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                let (l1, h1) = self.float_bounds(*t, next)?;
                let (l2, h2) = self.float_bounds(*f, next)?;
                Some((l1.min(l2), h1.max(h2)))
            }
            Op::Phi(arms)
                if matches!(self.types[inst.ty.0 as usize], TypeDef::Float)
                    && !arms.is_empty()
                    && arms.len() <= 4 =>
            {
                let mut lo = f32::INFINITY;
                let mut hi = f32::NEG_INFINITY;
                for &(a, _) in arms {
                    let (al, ah) = self.float_bounds(a, next)?;
                    lo = lo.min(al);
                    hi = hi.max(ah);
                }
                (lo.is_finite() && hi.is_finite() && lo <= hi).then_some((lo, hi))
            }
            Op::Call(f, args) => {
                let name = self.funcs[*f as usize].name.as_str();
                match (name, args.first().and_then(|&op| self.int_value(op))) {
                    ("dx.op.unary.f32", Some(7)) => Some((0.0, 1.0)),
                    ("dx.op.unary.f32", Some(6)) => {
                        let (l, h) = self.float_bounds(*args.get(1)?, next)?;
                        let lo = if l <= 0.0 && h >= 0.0 {
                            0.0
                        } else {
                            l.abs().min(h.abs())
                        };
                        Some((lo, l.abs().max(h.abs())))
                    }
                    ("dx.op.unary.f32", Some(12 | 13)) => {
                        let _ = self.float_bounds(*args.get(1)?, next)?;
                        Some((-1.0, 1.0))
                    }
                    ("dx.op.unary.f32", Some(21)) => {
                        let (l, h) = self.float_bounds(*args.get(1)?, next)?;
                        if h <= 120.0 {
                            let lo = if l < -150.0 { 0.0 } else { l.exp2() };
                            let hi = h.exp2();
                            (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
                        } else {
                            None
                        }
                    }
                    ("dx.op.unary.f32", Some(24)) => {
                        let (l, h) = self.float_bounds(*args.get(1)?, next)?;
                        (l >= 0.0).then(|| (l.sqrt(), h.sqrt()))
                    }
                    ("dx.op.binary.f32", Some(35)) => {
                        let (l1, h1) = self.float_bounds(*args.get(1)?, next)?;
                        let (l2, h2) = self.float_bounds(*args.get(2)?, next)?;
                        Some((l1.max(l2), h1.max(h2)))
                    }
                    ("dx.op.binary.f32", Some(36)) => {
                        let (l1, h1) = self.float_bounds(*args.get(1)?, next)?;
                        let (l2, h2) = self.float_bounds(*args.get(2)?, next)?;
                        Some((l1.min(l2), h1.min(h2)))
                    }
                    ("dx.op.tertiary.f32", Some(46)) => {
                        let [_, a, b, c] = args.as_slice() else {
                            return None;
                        };
                        let (pl, ph) = if a == b {
                            let (l, h) = self.float_bounds(*a, next)?;
                            sq_iv(l, h)?
                        } else {
                            let (l1, h1) = self.float_bounds(*a, next)?;
                            let (l2, h2) = self.float_bounds(*b, next)?;
                            mul_iv(l1, h1, l2, h2)?
                        };
                        let (cl, ch) = self.float_bounds(*c, next)?;
                        let (lo, hi) = (pl + cl, ph + ch);
                        (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Proves float `v` is strictly positive (`>= eps > 0.0`,
    /// never `0.0`, negative, or `NaN`) for every possible input.
    pub(crate) fn min_positive_bound(&self, v: V, depth: u32) -> Option<f32> {
        if let Some(x) = self.f32_value(v) {
            return (x.is_finite() && x > 0.0).then_some(x);
        }
        let V::Inst(idx) = v else { return None };
        let next = depth.checked_sub(1)?;
        let inst = &self.insts[idx as usize];
        match &inst.op {
            Op::Bin(Bin::Add, a, b) if matches!(self.types[inst.ty.0 as usize], TypeDef::Float) => {
                if let Some(e) = self.min_positive_bound(*a, next)
                    && self.is_nonneg_not_nan(*b, next)
                {
                    return Some(e);
                }
                if let Some(e) = self.min_positive_bound(*b, next)
                    && self.is_nonneg_not_nan(*a, next)
                {
                    return Some(e);
                }
            }
            Op::Select(_, t, f) => {
                if let (Some(a), Some(b)) = (
                    self.min_positive_bound(*t, next),
                    self.min_positive_bound(*f, next),
                ) {
                    return Some(a.min(b));
                }
            }
            Op::Phi(arms) if !arms.is_empty() && arms.len() <= 4 => {
                let mut best = f32::INFINITY;
                let mut ok = true;
                for &(a, _) in arms {
                    if let Some(e) = self.min_positive_bound(a, next) {
                        best = best.min(e);
                    } else {
                        ok = false;
                        break;
                    }
                }
                if ok && best.is_finite() && best > 0.0 {
                    return Some(best);
                }
            }
            Op::Call(f, args) => {
                let name = self.funcs[*f as usize].name.as_str();
                match (name, args.first().and_then(|&op| self.int_value(op))) {
                    ("dx.op.binary.f32", Some(35)) => {
                        let a = args.get(1).and_then(|&x| self.min_positive_bound(x, next));
                        let b = args.get(2).and_then(|&x| self.min_positive_bound(x, next));
                        match (a, b) {
                            (Some(x), Some(y)) => return Some(x.max(y)),
                            (Some(x), None) | (None, Some(x)) => return Some(x),
                            (None, None) => {}
                        }
                    }
                    ("dx.op.tertiary.f32", Some(46)) => {
                        if let [_, a, b, c] = args.as_slice()
                            && let Some(e) = self.min_positive_bound(*c, next)
                        {
                            let prod_nonneg = (*a == *b && !self.may_be_non_finite(*a, next))
                                || (self.is_nonneg_not_nan(*a, next)
                                    && self.is_nonneg_not_nan(*b, next));
                            if prod_nonneg {
                                return Some(e);
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        self.float_bounds(v, depth)
            .and_then(|(lo, _)| (lo > 0.0).then_some(lo))
    }

    /// Whether `v` may hold a non-finite float (`±Inf` or `NaN`) from a direct
    /// non-finite-producing op (`fdiv`/`v_rcp_f32`, `log2`, `rsqrt`, `exp2`, or
    /// a non-finite constant), traced up to `depth` hops through selects, phis,
    /// bitcasts, negations, and `fabs`.
    pub(crate) fn may_be_non_finite(&self, v: V, depth: u32) -> bool {
        match v {
            V::Const(_) => self.f32_value(v).is_some_and(|x| !x.is_finite()),
            V::Inst(idx) => {
                let inst = &self.insts[idx as usize];
                match &inst.op {
                    Op::Bin(Bin::SDiv, a, b) => {
                        if !matches!(self.types[inst.ty.0 as usize], TypeDef::Float) {
                            return false;
                        }
                        !(depth > 0
                            && !self.may_be_non_finite(*a, depth - 1)
                            && (self.min_positive_bound(*b, depth - 1).is_some()
                                || self
                                    .float_bounds(*b, depth - 1)
                                    .is_some_and(|(_, hi)| hi < 0.0)))
                    }
                    Op::Call(f, args) => {
                        let name = self.funcs[*f as usize].name.as_str();
                        if name == "dx.op.unary.f32" {
                            match args.first().and_then(|&op| self.int_value(op)) {
                                // 21 = Exp: exp2(<= 120.0) is always finite (even for -Inf).
                                Some(21) => {
                                    !(depth > 0
                                        && args.get(1).is_some_and(|&a| {
                                            self.is_nonpos_not_nan(a, depth - 1)
                                                || self
                                                    .float_bounds(a, depth - 1)
                                                    .is_some_and(|(_, hi)| hi <= 120.0)
                                        }))
                                }
                                // 23 = Log: log2(>= eps > 0) of a finite value is strictly finite.
                                Some(23) => {
                                    !(depth > 0
                                        && args.get(1).is_some_and(|&a| {
                                            !self.may_be_non_finite(a, depth - 1)
                                                && self.min_positive_bound(a, depth - 1).is_some()
                                        }))
                                }
                                // 25 = Rsqrt: rsqrt(>= eps > 0) is always finite.
                                Some(25) => {
                                    !(depth > 0
                                        && args
                                            .get(1)
                                            .and_then(|&a| self.min_positive_bound(a, depth - 1))
                                            .is_some())
                                }
                                // 6 = FAbs
                                Some(6) if depth > 0 => args
                                    .get(1)
                                    .is_some_and(|&a| self.may_be_non_finite(a, depth - 1)),
                                _ => false,
                            }
                        } else {
                            false
                        }
                    }
                    Op::Bin(Bin::Sub, a, b)
                        if depth > 0
                            && matches!(self.types[inst.ty.0 as usize], TypeDef::Float)
                            && self.f32_value(*a) == Some(0.0) =>
                    {
                        self.may_be_non_finite(*b, depth - 1)
                    }
                    Op::Select(_, t, f) if depth > 0 => {
                        self.may_be_non_finite(*t, depth - 1)
                            || self.may_be_non_finite(*f, depth - 1)
                    }
                    Op::Phi(arms) if depth > 0 => arms
                        .iter()
                        .any(|&(a, _)| self.may_be_non_finite(a, depth - 1)),
                    Op::Cast(Cast::Bitcast, x) if depth > 0 => {
                        self.may_be_non_finite(*x, depth - 1)
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// `select` is the select of an exact legacy product whose factors pass
    /// the host-multiply test, made exact only for a float class check
    /// elsewhere in the program: [`Module::optimise`] takes the plain product
    /// for it where no class check (or strict output) reads it.
    pub fn note_class_product(&mut self, select: V) {
        if let V::Inst(i) = select {
            self.class_products.push(i);
        }
    }

    /// `v` is tested by a float class check of the program.
    pub fn note_class_input(&mut self, v: V) {
        self.class_inputs.push(v);
    }

    /// The output elements whose values stay exact (`SV_Position`, depth):
    /// the legacy products they are computed from keep their zero tests in a
    /// program that tests float classes.
    pub fn set_strict_outputs(&mut self, ids: Vec<u32>) {
        self.strict_outputs = ids;
    }

    /// Marks in `cone` every instruction `seeds` are computed from, through
    /// joins, and through the program's stores once a load is among them
    /// (as [`Self::strict_fp_insts`] follows its seeds).
    pub(super) fn backward_cone(&self, seeds: &[V], cone: &mut [bool]) {
        let mut work: Vec<u32> = Vec::new();
        let mark = |v: V, cone: &mut [bool], work: &mut Vec<u32>| {
            if let V::Inst(idx) = v
                && !cone[idx as usize]
            {
                cone[idx as usize] = true;
                work.push(idx);
            }
        };
        for &v in seeds {
            mark(v, cone, &mut work);
        }
        let mut seeded_stores = false;
        while let Some(i) = work.pop() {
            if matches!(self.insts[i as usize].op, Op::Load(..)) && !seeded_stores {
                seeded_stores = true;
                for blk in &self.blocks {
                    for &s in &blk.body {
                        if let Op::Store(_, val) = self.insts[s as usize].op {
                            mark(val, cone, &mut work);
                        }
                    }
                }
            }
            for_each_operand(&self.insts[i as usize].op, |v| {
                mark(v, cone, &mut work);
            });
        }
    }

    /// Protect both the strict dataflow cone and local operations that can
    /// produce or consume non-finite values from `fast` and `FMad` contraction.
    pub(crate) fn strict_fp_insts(&self) -> Vec<bool> {
        // Cone split adapted from Arkenoz's vodka PR #1141 (1dad346e).
        // The walk uses the strict bit as its visited marker. Setting it for
        // local guards first would stop the walk before their operands.
        let mut strict = self.strict_fp_cone();
        // Even outside the cone, keep expected infinities such as 1.0 / 0.0
        // in ShallowWaterSim and log2(0.0) * 0.25 in PS_FoamIntensity.
        for blk in &self.blocks {
            for &i in &blk.body {
                let inst = &self.insts[i as usize];
                if strict[i as usize] || !matches!(self.types[inst.ty.0 as usize], TypeDef::Float) {
                    continue;
                }
                strict[i as usize] = match &inst.op {
                    Op::Bin(Bin::SDiv, _, _) => true,
                    Op::Bin(Bin::Add | Bin::Sub | Bin::Mul, a, b) => {
                        self.may_be_non_finite(*a, 2) || self.may_be_non_finite(*b, 2)
                    }
                    _ => false,
                };
            }
        }
        strict
    }

    /// Instructions contributing to outputs and checks that require strict math:
    /// - The full backward dataflow cone of every `storeOutput` /
    ///   `storeVertexOutput` targeting `self.strict_outputs` (`SV_Position`,
    ///   `SV_Depth*`, `SV_ClipDistance`, `SV_CullDistance`), including through
    ///   LDS loads/stores.
    /// - The full backward dataflow cone of `dx.op.isSpecialFloat.*` and
    ///   `fcmp ord` / `uno` so `nnan`/`ninf` never eliminates NaN/Inf checks
    ///   in iterative simulations (`ShallowWaterSim`, `PS_InteractionFoam`).
    pub(super) fn strict_fp_cone(&self) -> Vec<bool> {
        let mut strict = vec![false; self.insts.len()];
        let mut work: Vec<u32> = Vec::new();
        let mark = |v: V, strict: &mut [bool], work: &mut Vec<u32>| {
            if let V::Inst(idx) = v
                && !strict[idx as usize]
            {
                strict[idx as usize] = true;
                work.push(idx);
            }
        };
        let mut has_stores = false;
        for blk in &self.blocks {
            for &i in &blk.body {
                match &self.insts[i as usize].op {
                    Op::Store(..) => has_stores = true,
                    Op::Cmp(p, a, b) if matches!(*p, pred::ORD | pred::UNO) => {
                        mark(*a, &mut strict, &mut work);
                        mark(*b, &mut strict, &mut work);
                    }
                    Op::Call(f, args) => {
                        let name = self.funcs[*f as usize].name.as_str();
                        if !self.strict_outputs.is_empty()
                            && (name.starts_with("dx.op.storeOutput.")
                                || name.starts_with("dx.op.storeVertexOutput."))
                            && let Some(&sig_v) = args.get(1)
                            && let Some(sig_id) = self.int_value(sig_v)
                            && u32::try_from(sig_id)
                                .ok()
                                .is_some_and(|id| self.strict_outputs.contains(&id))
                            && let Some(&val) = args.get(4)
                        {
                            mark(val, &mut strict, &mut work);
                        } else if name.starts_with("dx.op.isSpecialFloat.")
                            && let Some(&val) = args.get(1)
                        {
                            mark(val, &mut strict, &mut work);
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut seeded_lds = false;
        while let Some(i) = work.pop() {
            if matches!(self.insts[i as usize].op, Op::Load(..)) && has_stores && !seeded_lds {
                seeded_lds = true;
                for blk in &self.blocks {
                    for &s in &blk.body {
                        if let Op::Store(_, val) = self.insts[s as usize].op {
                            mark(val, &mut strict, &mut work);
                        }
                    }
                }
            }
            for_each_operand(&self.insts[i as usize].op, |v| {
                mark(v, &mut strict, &mut work);
            });
        }
        strict
    }

    /// The noted legacy products ([`Self::note_class_product`]) that neither
    /// a class check, an ordered or unordered compare nor a strict output is
    /// computed from, as plain products.
    pub(super) fn relax_class_products(&mut self) -> bool {
        if self.class_products.is_empty() {
            return false;
        }
        let noted = std::mem::take(&mut self.class_products);
        let mut strict = self.strict_fp_insts();
        let inputs = self.class_inputs.clone();
        self.backward_cone(&inputs, &mut strict);
        let mut repl = vec![None; self.insts.len()];
        let mut changed = false;
        for i in noted {
            if strict[i as usize] {
                continue;
            }
            let Op::Select(_, zero, product) = self.insts[i as usize].op else {
                continue;
            };
            let V::Inst(p) = product else {
                continue;
            };
            if self.f32_value(zero).map(f32::to_bits) != Some(0)
                || !matches!(self.insts[p as usize].op, Op::Bin(Bin::Mul, _, _))
            {
                continue;
            }
            repl[i as usize] = Some(product);
            changed = true;
        }
        if changed {
            for blk in &mut self.blocks {
                blk.body.retain(|&i| repl[i as usize].is_none());
            }
            self.rewrite_values(&repl);
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{Attr, Bin, Module, Op, Term, V, pred};

    /// A call of `dx.op.<name>` in block `b` with `args` after its opcode.
    fn dx(m: &mut Module, b: usize, name: &str, float: bool, args: &[V]) -> V {
        let ret = if float { m.float() } else { m.void() };
        let i32t = m.int(32);
        let mut params = vec![i32t];
        params.extend(args.iter().map(|&a| m.type_of(a)));
        let fty = m.func_ty(ret, params);
        m.ptr(fty);
        let attr = if float {
            Attr::ReadNone
        } else {
            Attr::NoUnwind
        };
        let f = m.function(&format!("dx.op.{name}"), fty, Some(attr), false);
        let mut all = vec![m.i32(0)];
        all.extend_from_slice(args);
        m.call(b, f, all)
    }

    /// The exact legacy product of `x` and `y`, noted as one the clean-up
    /// may make plain.
    fn noted_product(m: &mut Module, b: usize, x: V, y: V) -> V {
        let mul = m.bin(b, Bin::Mul, x, y);
        let zero = m.f32(0);
        let xz = m.cmp(b, pred::OEQ, x, zero);
        let yz = m.cmp(b, pred::OEQ, y, zero);
        let z = m.bin(b, Bin::Or, xz, yz);
        let p = m.select(b, z, zero, mul);
        m.note_class_product(p);
        p
    }

    /// Whether `v`, the value output `id` of the module was stored, is a
    /// plain product.
    fn stored_plain(m: &Module, store: V) -> bool {
        let V::Inst(s) = store else { panic!() };
        let Op::Call(_, args) = &m.insts[s as usize].op else {
            panic!()
        };
        let V::Inst(v) = args[4] else { panic!() };
        matches!(m.insts[v as usize].op, Op::Bin(Bin::Mul, _, _))
    }

    #[test]
    fn a_noted_product_stays_exact_only_for_a_class_check_or_a_strict_output() {
        // (the output that stays exact, whether the product stored to output
        // 1 is tested for its class) -> the products of outputs 1 and 2 plain
        for (strict, checked, plain) in [
            (None, false, [true, true]),
            (Some(1), false, [false, true]),
            (Some(2), false, [true, false]),
            (None, true, [false, true]),
        ] {
            let mut m = Module::default();
            let b = m.new_block();
            let ids = [1, 2, 3].map(|i| m.i32(i));
            let [x, y, w] = ids.map(|id| dx(&mut m, b, "loadInput.f32", true, &[id]));
            let (zero, col) = (m.i32(0), m.i8(0));
            let stores = [(1, y), (2, w)].map(|(id, other)| {
                let p = noted_product(&mut m, b, x, other);
                if checked && id == 1 {
                    m.note_class_input(p);
                }
                let id = m.i32(id);
                dx(&mut m, b, "storeOutput.f32", false, &[id, zero, col, p])
            });
            m.terminate(b, Term::Ret);
            m.set_strict_outputs(strict.into_iter().collect());
            assert_eq!(m.relax_class_products(), plain != [false, false]);
            assert_eq!(
                stores.map(|s| stored_plain(&m, s)),
                plain,
                "{strict:?} {checked}"
            );
        }
    }
}
