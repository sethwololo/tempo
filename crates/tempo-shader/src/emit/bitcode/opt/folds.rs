//! Folds ([`super::GUARDS`]): the exact rules of vodka's `simplify` that
//! [`Module::simplify`] ([`super::FOLD`]) does not have. A multiplication,
//! division or remainder by a power of two is a shift or a mask, constants
//! applied one after another are applied once, a mask or clamp the bounds
//! of its operand make needless gives the operand, a comparison of a select
//! between constants is its condition, a select between bits is the logic
//! it spells, and the integer calls (minimum, maximum, multiply-add,
//! bitfield extract, bit counts) of constants are constants.
//!
//! From vodka `crates/larp-shader/src/emit/bitcode/opt.rs` (`simplify`
//! without its float rules, which need fast math or its float bounds;
//! `integer_compare`, `u32_upper_bound`, `split_add_sub_k`,
//! `low_zero_bits`, `is_wave_uniform_handle_index`,
//! `match_mbcnt_excess_32`), kept in its shape; what vodka switches by
//! `LARP_WAVE32_INTRINSICS` is as it has it by default.

use super::super::{Bin, Cast, Const, Module, Op, V, pred};
use super::{mask, signed};

/// Both operands have the same integer width and the predicate is EQ through SLE.
fn integer_compare(p: u8, x: u64, y: u64, bits: u32) -> bool {
    match p {
        pred::EQ => x == y,
        pred::NE => x != y,
        pred::IUGT => x > y,
        pred::IUGE => x >= y,
        pred::IULT => x < y,
        pred::IULE => x <= y,
        pred::SGT => signed(bits, x) > signed(bits, y),
        pred::SGE => signed(bits, x) >= signed(bits, y),
        pred::SLT => signed(bits, x) < signed(bits, y),
        pred::SLE => signed(bits, x) <= signed(bits, y),
        _ => unreachable!("non-integer comparison"),
    }
}

impl Module {
    /// [`Module::simplify`] with every exact rule vodka's has: the value
    /// instruction `i` is known to have without it, if any (a constant or an
    /// earlier value). May instead give `i` simpler operands or make it a
    /// simpler instruction (`changed` says so).
    pub(super) fn simplify_further(&mut self, i: u32, changed: &mut bool) -> Option<V> {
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
                    ) => return Some(a),
                    (Bin::Add | Bin::Or | Bin::Xor, Some(0), _) => return Some(b),
                    (Bin::Mul | Bin::UDiv, _, Some(1)) => return Some(a),
                    (Bin::Mul, Some(1), _) => return Some(b),
                    (Bin::Mul | Bin::And, _, Some(0)) => return Some(b),
                    (Bin::Mul | Bin::And, Some(0), _) => return Some(a),
                    (Bin::And, _, Some(m)) if m == all => return Some(a),
                    (Bin::And, Some(m), _) if m == all => return Some(b),
                    (Bin::And, _, Some(m)) | (Bin::And, Some(m), _) if bits == 32 => {
                        let (inner, kv) = if kb.is_some() { (a, b) } else { (b, a) };
                        let m32 = m as u32;
                        if let V::Inst(li) = inner
                            && let Op::Bin(Bin::LShr, sv, lshr_kv) = self.insts[li as usize].op
                            && let Some((32, k_sh)) = self.int_k(lshr_kv)
                            && k_sh > 0
                            && k_sh < 32
                            && let V::Inst(si) = sv
                            && let Op::Bin(Bin::Shl, x, shl_kv) = self.insts[si as usize].op
                            && self.int_k(shl_kv) == Some((32, k_sh))
                            && (m32 >> (32 - k_sh)) == 0
                        {
                            self.insts[i as usize].op = Op::Bin(Bin::And, x, kv);
                            *changed = true;
                            return None;
                        }
                        if m32 < u32::MAX && (m32 + 1).is_power_of_two() {
                            let k_bits = (m32 + 1).trailing_zeros();
                            // `and(Ubfe(w, off, x), (1 << k) - 1)` -> `Ubfe(k, off, x)` when `k < w`,
                            // or `inner` when `k >= w`.
                            if let Some(&[op_v, w_v, off_v, val_v]) =
                                self.call_args(inner, "dx.op.tertiary.i32")
                                && self.int_value(op_v) == Some(52)
                                && let Some(w) = self.int_value(w_v)
                                && (1..32).contains(&w)
                            {
                                let w32 = w as u32;
                                if k_bits >= w32 {
                                    return Some(inner);
                                }
                                if let V::Inst(ui) = inner
                                    && let Op::Call(uf, _) = self.insts[ui as usize].op
                                {
                                    let kw = self.i32(k_bits);
                                    self.insts[i as usize].op =
                                        Op::Call(uf, vec![op_v, kw, off_v, val_v]);
                                    *changed = true;
                                    return None;
                                }
                            }
                            if self.u32_upper_bound(inner, 4) <= m32 {
                                return Some(inner);
                            }
                            if let V::Inst(ai) = inner
                                && let Op::Bin(Bin::Add, x, y) = self.insts[ai as usize].op
                            {
                                let p_bits = (m32 + 1).trailing_zeros();
                                let rem = if self.low_zero_bits(x) >= p_bits {
                                    Some(y)
                                } else if self.low_zero_bits(y) >= p_bits {
                                    Some(x)
                                } else {
                                    None
                                };
                                if let Some(other) = rem {
                                    if self.u32_upper_bound(other, 4) <= m32 {
                                        return Some(other);
                                    }
                                    self.insts[i as usize].op = Op::Bin(Bin::And, other, kv);
                                    *changed = true;
                                    return None;
                                }
                            }
                        }
                    }
                    (Bin::Mul, _, Some(kb))
                        if bits == 32 && kb > 1 && (kb as u32).is_power_of_two() =>
                    {
                        let shift = self.k(ty, 32, u64::from((kb as u32).trailing_zeros()));
                        self.insts[i as usize].op = Op::Bin(Bin::Shl, a, shift);
                        *changed = true;
                        return None;
                    }
                    (Bin::Mul, Some(ka), _)
                        if bits == 32 && ka > 1 && (ka as u32).is_power_of_two() =>
                    {
                        let shift = self.k(ty, 32, u64::from((ka as u32).trailing_zeros()));
                        self.insts[i as usize].op = Op::Bin(Bin::Shl, b, shift);
                        *changed = true;
                        return None;
                    }
                    (Bin::UDiv, _, Some(kb))
                        if bits == 32 && kb > 1 && (kb as u32).is_power_of_two() =>
                    {
                        let shift = self.k(ty, 32, u64::from((kb as u32).trailing_zeros()));
                        self.insts[i as usize].op = Op::Bin(Bin::LShr, a, shift);
                        *changed = true;
                        return None;
                    }
                    (Bin::URem, _, Some(kb))
                        if bits == 32 && kb != 0 && (kb as u32).is_power_of_two() =>
                    {
                        let m = self.k(ty, 32, kb - 1);
                        self.insts[i as usize].op = Op::Bin(Bin::And, a, m);
                        *changed = true;
                        return None;
                    }
                    (Bin::Or, _, Some(m)) if m == all => return Some(b),
                    (Bin::Or, Some(m), _) if m == all => return Some(a),
                    (Bin::And | Bin::Or, _, _) if a == b => return Some(a),
                    (Bin::And | Bin::Or, _, _) => {
                        if bits == 1 && (self.bool_not(a) == Some(b) || self.bool_not(b) == Some(a))
                        {
                            return Some(self.bool(op == Bin::Or));
                        }
                        // Idempotent absorption: `a & (a & b) -> a & b`, `a | (a | b) -> a | b`.
                        if let Some(&Op::Bin(op2, x, y)) = self.op_of(a)
                            && op2 == op
                            && (x == b || y == b)
                        {
                            return Some(a);
                        }
                        if let Some(&Op::Bin(op2, x, y)) = self.op_of(b)
                            && op2 == op
                            && (x == a || y == a)
                        {
                            return Some(b);
                        }
                    }
                    (Bin::Sub | Bin::Xor, _, _) if a == b => return Some(self.k(ty, bits, 0)),
                    (Bin::Add, None, None) => {
                        if let (Some(x1), Some(x2)) = (
                            self.match_mbcnt_clamped_32(a),
                            self.match_mbcnt_excess_32(b),
                        ) && x1 == x2
                        {
                            return Some(x1);
                        }
                        if let (Some(x1), Some(x2)) = (
                            self.match_mbcnt_clamped_32(b),
                            self.match_mbcnt_excess_32(a),
                        ) && x1 == x2
                        {
                            return Some(x1);
                        }
                        let countbits_zero_select = |v: V| -> Option<(u32, V, V, bool, V)> {
                            let V::Inst(ci) = v else { return None };
                            let Op::Call(f, args) = &self.insts[ci as usize].op else {
                                return None;
                            };
                            if self.funcs[*f as usize].name != "dx.op.unaryBits.i32" {
                                return None;
                            }
                            let [op_v, sel_v] = args.as_slice() else {
                                return None;
                            };
                            if self.int_k(*op_v) != Some((32, 31)) {
                                return None;
                            }
                            let V::Inst(si) = *sel_v else { return None };
                            let Op::Select(c, t, f_arm) = self.insts[si as usize].op else {
                                return None;
                            };
                            if self.int_k(t) == Some((32, 0)) {
                                Some((*f, *op_v, c, false, f_arm))
                            } else if self.int_k(f_arm) == Some((32, 0)) {
                                Some((*f, *op_v, c, true, t))
                            } else {
                                None
                            }
                        };
                        if let (
                            Some((f, op_v, ca, xa_on_true, xa)),
                            Some((_, _, cb, xb_on_true, xb)),
                        ) = (countbits_zero_select(a), countbits_zero_select(b))
                            && ca == cb
                            && xa == xb
                            && xa_on_true != xb_on_true
                        {
                            self.insts[i as usize].op = Op::Call(f, vec![op_v, xa]);
                            *changed = true;
                            return None;
                        }
                    }
                    _ => {}
                }
                if op == Bin::LShr
                    && let Some(kb) = kb.filter(|&n| n < u64::from(bits))
                    && let Some(&Op::Bin(Bin::Shl, x, left)) = self.op_of(a)
                    && let Some((w, ka)) = self.int_k(left)
                    && w == bits
                {
                    if bits == 32
                        && ka > 0
                        && ka <= kb
                        && self.u32_upper_bound(x, 4) <= (u32::MAX >> (ka as u32))
                    {
                        if ka == kb {
                            return Some(x);
                        }
                        let diff = self.k(ty, 32, kb - ka);
                        self.insts[i as usize].op = Op::Bin(Bin::LShr, x, diff);
                        *changed = true;
                        return None;
                    }
                    if ka == kb {
                        let low = self.k(ty, bits, all >> kb);
                        self.insts[i as usize].op = Op::Bin(Bin::And, x, low);
                        *changed = true;
                        return None;
                    }
                }
                if op == Bin::Add
                    && let Some((inner_v, k2)) = match (ka, kb) {
                        (None, Some(k)) => Some((a, k)),
                        (Some(k), None) => Some((b, k)),
                        _ => None,
                    }
                    && let Some((x, k_inner)) = self.split_add_sub_k(bits, inner_v)
                {
                    let net = k_inner.wrapping_add(k2) & all;
                    if net == 0 {
                        return Some(x);
                    }
                    let kv = self.k(ty, bits, net);
                    self.insts[i as usize].op = Op::Bin(Bin::Add, x, kv);
                    *changed = true;
                    return None;
                }
                if op == Bin::Sub
                    && let Some(k2) = kb
                    && let Some((x, k_inner)) = self.split_add_sub_k(bits, a)
                {
                    let net = k_inner.wrapping_sub(k2) & all;
                    if net == 0 {
                        return Some(x);
                    }
                    let kv = self.k(ty, bits, net);
                    self.insts[i as usize].op = Op::Bin(Bin::Add, x, kv);
                    *changed = true;
                    return None;
                }
                // Reassociate constant pairs: `(x op k1) op k2 -> x op (k1 op k2)`.
                if matches!(op, Bin::And | Bin::Or | Bin::Xor) {
                    let (inner_v, k2) = match (ka, kb) {
                        (None, Some(k)) => (a, k),
                        (Some(k), None) => (b, k),
                        _ => return None,
                    };
                    if let V::Inst(j) = inner_v
                        && let Op::Bin(op2, x, y) = self.insts[j as usize].op
                        && op2 == op
                    {
                        let pair = match (self.int_k(x), self.int_k(y)) {
                            (None, Some((_, k1))) => Some((x, k1)),
                            (Some((_, k1)), None) => Some((y, k1)),
                            _ => None,
                        };
                        if let Some((base, k1)) = pair {
                            let combined = match op {
                                Bin::And => k1 & k2,
                                Bin::Or => k1 | k2,
                                Bin::Xor => k1 ^ k2,
                                _ => unreachable!(),
                            };
                            if matches!(op, Bin::Or | Bin::Xor) && combined == 0 {
                                return Some(base);
                            }
                            if op == Bin::And && combined == all {
                                return Some(base);
                            }
                            if op == Bin::And && combined == 0 {
                                return Some(self.k(ty, bits, 0));
                            }
                            let kc = self.k(ty, bits, combined);
                            self.insts[i as usize].op = Op::Bin(op, base, kc);
                            *changed = true;
                        }
                    }
                }
                None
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
                let holds = |x, y, bits| integer_compare(p, x, y, bits);
                if let (Some((bits, x)), Some((_, y))) = (self.int_k(a), self.int_k(b)) {
                    return Some(self.bool(holds(x, y, bits)));
                }
                if a == b {
                    return Some(self.bool(holds(0, 0, 32)));
                }
                if let Some((32, kb)) = self.int_k(b) {
                    let ub = self.u32_upper_bound(a, 4);
                    if ub < kb as u32 {
                        return match p {
                            pred::IULT | pred::IULE | pred::NE => Some(self.bool(true)),
                            pred::IUGE | pred::IUGT | pred::EQ => Some(self.bool(false)),
                            _ => None,
                        };
                    }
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
                if matches!(p, pred::EQ | pred::NE) {
                    for (cand, other) in [(a, b), (b, a)] {
                        if self.int_k(other) == Some((32, 0))
                            && let V::Inst(ci) = cand
                            && let Op::Call(f, args) = &self.insts[ci as usize].op
                            && self.funcs[*f as usize].name == "dx.op.unaryBits.i32"
                            && let [op_v, x] = args.as_slice()
                            && self.int_k(*op_v) == Some((32, 31))
                        {
                            self.insts[i as usize].op = Op::Cmp(p, *x, other);
                            *changed = true;
                            return None;
                        }
                        if self.int_k(other) == Some((32, 0))
                            && let V::Inst(ci) = cand
                            && let Op::Call(f, args) = &self.insts[ci as usize].op
                            && self.funcs[*f as usize].name == "dx.op.binary.i32"
                            && let [op_v, x, k_v] = args.as_slice()
                            && self.int_k(*op_v) == Some((32, 40))
                            && (self.int_k(*k_v).is_some_and(|(kb, kv)| kb == 32 && kv != 0)
                                || self.int_k(*x).is_some_and(|(kb, kv)| kb == 32 && kv != 0))
                        {
                            let val =
                                if self.int_k(*k_v).is_some_and(|(kb, kv)| kb == 32 && kv != 0) {
                                    *x
                                } else {
                                    *k_v
                                };
                            self.insts[i as usize].op = Op::Cmp(p, val, other);
                            *changed = true;
                            return None;
                        }
                        if let Some((bits_k, k)) = self.int_k(other)
                            && let V::Inst(si) = cand
                            && let Op::Select(c, t, f) = self.insts[si as usize].op
                            && let (Some((bits_t, kt)), Some((bits_f, kf))) =
                                (self.int_k(t), self.int_k(f))
                            && bits_t == bits_k
                            && bits_f == bits_k
                            && self.int_bits(self.type_of(c)) == Some(1)
                        {
                            if k == kt && k != kf {
                                if p == pred::EQ {
                                    return Some(c);
                                }
                                let bt = self.bool(true);
                                self.insts[i as usize].op = Op::Bin(Bin::Xor, c, bt);
                                *changed = true;
                                return None;
                            }
                            if k == kf && k != kt {
                                if p == pred::NE {
                                    return Some(c);
                                }
                                let bt = self.bool(true);
                                self.insts[i as usize].op = Op::Bin(Bin::Xor, c, bt);
                                *changed = true;
                                return None;
                            }
                            if k != kt && k != kf {
                                return Some(self.bool(p == pred::NE));
                            }
                        }
                    }
                }
                None
            }
            Op::Select(mut c, mut t, mut f) => {
                if let Some((_, c)) = self.int_k(c) {
                    return Some(if c != 0 { t } else { f });
                }
                let mut inner = false;
                // `select (xor c, true), t, f` -> `select c, f, t`.
                while let V::Inst(ci) = c
                    && let Op::Bin(Bin::Xor, x, y) = self.insts[ci as usize].op
                {
                    let next = match (self.int_k(x), self.int_k(y)) {
                        (None, Some((1, 1))) => Some(x),
                        (Some((1, 1)), None) => Some(y),
                        _ => None,
                    };
                    let Some(orig_c) = next else { break };
                    c = orig_c;
                    std::mem::swap(&mut t, &mut f);
                    inner = true;
                }
                // Under the same condition an inner select is one of its
                // operands (two guarded writes of one register in a row).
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
                if self.int_bits(ty) == Some(32)
                    && let V::Inst(ci) = c
                    && let Op::Cmp(p, x, kv) = self.insts[ci as usize].op
                    && let Some((32, k)) = self.int_k(kv)
                {
                    let is_umin_k = match p {
                        pred::IUGE | pred::IUGT => t == kv && f == x,
                        pred::IULT | pred::IULE => t == x && f == kv,
                        _ => false,
                    };
                    if is_umin_k && u64::from(self.u32_upper_bound(x, 4)) <= k {
                        return Some(x);
                    }
                }
                if self.int_bits(ty) == Some(1) && self.int_bits(self.type_of(c)) == Some(1) {
                    let kt = self.int_k(t).map(|k| k.1);
                    let kf = self.int_k(f).map(|k| k.1);
                    match (kt, kf) {
                        (Some(1), Some(0)) => return Some(c),
                        (Some(0), Some(1)) => {
                            let one = self.bool(true);
                            self.insts[i as usize].op = Op::Bin(Bin::Xor, c, one);
                            *changed = true;
                            return None;
                        }
                        (_, Some(0)) => {
                            self.insts[i as usize].op = Op::Bin(Bin::And, c, t);
                            *changed = true;
                            return None;
                        }
                        (Some(1), _) => {
                            self.insts[i as usize].op = Op::Bin(Bin::Or, c, f);
                            *changed = true;
                            return None;
                        }
                        _ => {}
                    }
                }
                if inner {
                    self.insts[i as usize].op = Op::Select(c, t, f);
                    *changed = true;
                }
                None
            }
            Op::Cast(op, x) => {
                let through = match x {
                    V::Inst(y) => match self.insts[y as usize].op {
                        Op::Cast(op2, z) => Some((op2, z)),
                        _ => None,
                    },
                    _ => None,
                };
                match op {
                    Cast::Bitcast => {
                        if let Some(v) = self.fold_bitcast(x, ty) {
                            return Some(v);
                        }
                        // Retype the select only when both casts cancel or
                        // fold to constants, so this introduces no new casts.
                        if let Some(&Op::Select(c, a, b)) = self.op_of(x)
                            && let Some(a) = self.fold_bitcast(a, ty)
                            && let Some(b) = self.fold_bitcast(b, ty)
                        {
                            self.insts[i as usize].op = Op::Select(c, a, b);
                            *changed = true;
                        }
                        None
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
            Op::Extract(V::Inst(agg), idx) => {
                if let Op::Call(f, args) = &self.insts[agg as usize].op
                    && self.funcs[*f as usize].name == "dx.op.waveActiveBallot"
                {
                    if args.get(1).and_then(|&c| self.int_k(c)) == Some((1, 0)) {
                        return Some(self.k(ty, 32, 0));
                    }
                    let mw = crate::emit::lower::host_max_wave();
                    if (mw > 0 && mw <= 32 && idx >= 1) || (mw > 0 && mw <= 64 && idx >= 2) {
                        return Some(self.k(ty, 32, 0));
                    }
                }
                None
            }
            Op::Call(f, ref args) => {
                let name = self.funcs[f as usize].name.as_str();
                if name == "dx.op.unaryBits.i32"
                    && let [op_v, x] = args.as_slice()
                    && let Some((32, op_code @ (31 | 32))) = self.int_k(*op_v)
                {
                    if let Some((32, kx)) = self.int_k(*x) {
                        let res = match op_code {
                            31 => u64::from((kx as u32).count_ones()),
                            32 => {
                                let k32 = kx as u32;
                                if k32 == 0 {
                                    u64::from(u32::MAX)
                                } else {
                                    u64::from(k32.trailing_zeros())
                                }
                            }
                            _ => unreachable!(),
                        };
                        return Some(self.k(ty, 32, res));
                    }
                    if op_code == 31 {
                        let extract_low_mask_shift = |val: V| -> Option<V> {
                            let V::Inst(sub_i) = val else { return None };
                            let Op::Bin(Bin::Sub, shl_v, one_v) = self.insts[sub_i as usize].op
                            else {
                                return None;
                            };
                            if self.int_k(one_v) != Some((32, 1)) {
                                return None;
                            }
                            let V::Inst(shl_i) = shl_v else { return None };
                            let Op::Bin(Bin::Shl, one2_v, sh_v) = self.insts[shl_i as usize].op
                            else {
                                return None;
                            };
                            (self.int_k(one2_v) == Some((32, 1))).then_some(sh_v)
                        };
                        if let Some(sh_v) = extract_low_mask_shift(*x) {
                            if let V::Inst(sh_i) = sh_v
                                && let Op::Bin(Bin::And, _, m31) = self.insts[sh_i as usize].op
                                && self.int_k(m31) == Some((32, 31))
                            {
                                return Some(sh_v);
                            }
                            if self.u32_upper_bound(sh_v, 4) < 32 {
                                return Some(sh_v);
                            }
                        }
                        if let V::Inst(sel_i) = *x
                            && let Op::Select(cond, t, f_arm) = self.insts[sel_i as usize].op
                            && let V::Inst(cmp_i) = cond
                            && let Op::Cmp(p, below, k32) = self.insts[cmp_i as usize].op
                            && self.int_k(k32) == Some((32, 32))
                        {
                            let matches_low_mask = |val: V| -> bool {
                                let Some(sh_v) = extract_low_mask_shift(val) else {
                                    return false;
                                };
                                if sh_v == below {
                                    return true;
                                }
                                let V::Inst(and_i) = sh_v else { return false };
                                matches!(
                                    self.insts[and_i as usize].op,
                                    Op::Bin(Bin::And, b2, m31) if b2 == below && self.int_k(m31) == Some((32, 31))
                                )
                            };
                            let rewrite_select = if p == pred::IUGE
                                && self.int_k(t) == Some((32, 0xffff_ffff))
                                && matches_low_mask(f_arm)
                            {
                                Some(Op::Select(cond, k32, below))
                            } else if p == pred::IULT
                                && self.int_k(f_arm) == Some((32, 0xffff_ffff))
                                && matches_low_mask(t)
                            {
                                Some(Op::Select(cond, below, k32))
                            } else {
                                None
                            };
                            if let Some(op) = rewrite_select {
                                self.insts[i as usize].op = op;
                                *changed = true;
                                return None;
                            }
                        }
                    }
                }
                if name == "dx.op.unary.i32"
                    && let [op_v, x] = args.as_slice()
                    && self.int_k(*op_v) == Some((32, 30))
                    && let Some((32, kx)) = self.int_k(*x)
                {
                    return Some(self.k(ty, 32, u64::from((kx as u32).reverse_bits())));
                }
                if name == "dx.op.createHandleFromHeap"
                    && let Some(&idx) = args.get(1)
                    && let Some(&nu) = args.get(3)
                    && self.int_k(nu) == Some((1, 1))
                    && self.is_wave_uniform_handle_index(idx)
                {
                    let f_false = self.bool(false);
                    if let Op::Call(_, ref mut mut_args) = self.insts[i as usize].op {
                        mut_args[3] = f_false;
                        *changed = true;
                    }
                    return None;
                }
                if name == "dx.op.binary.i32"
                    && let &[opcode, a, b] = args.as_slice()
                    && self.int_bits(ty) == Some(32)
                {
                    let opcode = self.int_value(opcode)?;
                    if !matches!(opcode, 37..=40) {
                        return None;
                    }
                    if a == b {
                        return Some(a);
                    }
                    for (val, k) in [(a, b), (b, a)] {
                        if let Some((_, kv)) = self.int_k(k) {
                            match (opcode, kv as u32) {
                                (39, 0) | (40, u32::MAX) => return Some(val),
                                (39, u32::MAX) | (40, 0) => return Some(k),
                                (37, 0x8000_0000) | (38, 0x7FFF_FFFF) => return Some(val),
                                (37, 0x7FFF_FFFF) | (38, 0x8000_0000) => return Some(k),
                                _ => {}
                            }
                        }
                    }
                    let ((_, x), (_, y)) = (self.int_k(a)?, self.int_k(b)?);
                    let keep_a = match opcode {
                        37 => (x as i32) >= (y as i32),
                        38 => (x as i32) <= (y as i32),
                        39 => x >= y,
                        _ => x <= y,
                    };
                    return Some(if keep_a { a } else { b });
                }
                if name == "dx.op.tertiary.i32"
                    && let &[opcode, a, b, c] = args.as_slice()
                    && self.int_bits(ty) == Some(32)
                {
                    let opcode = self.int_value(opcode)?;
                    if matches!(opcode, 48 | 49) {
                        let (ka, kb, kc) =
                            (self.int_value(a), self.int_value(b), self.int_value(c));
                        self.insts[i as usize].op = match (ka, kb, kc) {
                            (Some(x), Some(y), Some(z)) => {
                                return Some(self.i32(
                                    (x as u32).wrapping_mul(y as u32).wrapping_add(z as u32),
                                ));
                            }
                            (Some(0), _, _) | (_, Some(0), _) => return Some(c),
                            (Some(1), _, _) => Op::Bin(Bin::Add, b, c),
                            (_, Some(1), _) => Op::Bin(Bin::Add, a, c),
                            (_, _, Some(0)) => Op::Bin(Bin::Mul, a, b),
                            _ => return None,
                        };
                        *changed = true;
                        return None;
                    }
                    // Ubfe(width, offset, value): constant-fold or collapse Ubfe(w, off, x << off) -> x & mask.
                    if opcode == 52
                        && let (Some(w), Some(off)) = (self.int_value(a), self.int_value(b))
                        && w < 32
                        && off < 32
                    {
                        let (w, off) = (w as u32, off as u32);
                        if w == 0 {
                            return Some(self.i32(0));
                        }
                        if let Some(val) = self.int_value(c) {
                            let v = val as u32;
                            let res = if w + off < 32 {
                                (v << (32 - w - off)) >> (32 - w)
                            } else {
                                v >> off
                            };
                            return Some(self.i32(res));
                        }
                        if off > 0
                            && let V::Inst(ci) = c
                            && let Op::Bin(Bin::Shl, x, sk) = self.insts[ci as usize].op
                            && self.int_k(sk) == Some((32, u64::from(off)))
                        {
                            let eff_w = w.min(32 - off);
                            let m = self.i32((1u32 << eff_w) - 1);
                            self.insts[i as usize].op = Op::Bin(Bin::And, x, m);
                            *changed = true;
                            return None;
                        }
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn u32_upper_bound(&self, v: V, depth: u32) -> u32 {
        if let Some((32, k)) = self.int_k(v) {
            return k as u32;
        }
        if depth == 0 {
            return u32::MAX;
        }
        let V::Inst(idx) = v else {
            return u32::MAX;
        };
        match &self.insts[idx as usize].op {
            Op::Bin(Bin::And, a, b) => self
                .u32_upper_bound(*a, depth - 1)
                .min(self.u32_upper_bound(*b, depth - 1)),
            Op::Bin(Bin::LShr, a, b) => {
                if let Some((32, sh)) = self.int_k(*b)
                    && sh < 32
                {
                    self.u32_upper_bound(*a, depth - 1) >> sh
                } else {
                    u32::MAX
                }
            }
            Op::Bin(Bin::Add, a, b) => self
                .u32_upper_bound(*a, depth - 1)
                .saturating_add(self.u32_upper_bound(*b, depth - 1)),
            Op::Cast(Cast::ZExt, x) => {
                if let Some(from_bits) = self.int_bits(self.type_of(*x))
                    && from_bits < 32
                {
                    let src_max = ((1u64 << from_bits) - 1) as u32;
                    self.u32_upper_bound(*x, depth - 1).min(src_max)
                } else {
                    u32::MAX
                }
            }
            Op::Select(_cond, t, f) => {
                if let Some(x) = self.match_mbcnt_excess_32(v) {
                    let ub = self.u32_upper_bound(x, depth - 1);
                    if ub < u32::MAX {
                        return ub.saturating_sub(32);
                    }
                }
                self.u32_upper_bound(*t, depth - 1)
                    .max(self.u32_upper_bound(*f, depth - 1))
            }
            Op::Call(f, args) if self.funcs[*f as usize].name == "dx.op.binary.i32" => {
                if let [op_v, a, b] = args.as_slice()
                    && self.int_k(*op_v) == Some((32, 40))
                {
                    self.u32_upper_bound(*a, depth - 1)
                        .min(self.u32_upper_bound(*b, depth - 1))
                } else {
                    u32::MAX
                }
            }
            Op::Call(f, _) if self.funcs[*f as usize].name == "dx.op.waveGetLaneIndex" => {
                let mw = crate::emit::lower::host_max_wave();
                if mw > 0 && mw <= 64 { mw - 1 } else { u32::MAX }
            }
            _ => u32::MAX,
        }
    }

    fn split_add_sub_k(&self, bits: u32, v: V) -> Option<(V, u64)> {
        let V::Inst(id) = v else { return None };
        match self.insts[id as usize].op {
            Op::Bin(Bin::Add, a, b) => {
                if let Some((b_bits, kb)) = self.int_k(b)
                    && b_bits == bits
                {
                    Some((a, kb))
                } else if let Some((a_bits, ka)) = self.int_k(a)
                    && a_bits == bits
                {
                    Some((b, ka))
                } else {
                    None
                }
            }
            Op::Bin(Bin::Sub, a, b) => {
                if let Some((b_bits, kb)) = self.int_k(b)
                    && b_bits == bits
                {
                    Some((a, kb.wrapping_neg()))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn low_zero_bits(&self, v: V) -> u32 {
        if let Some((32, k)) = self.int_k(v) {
            return (k as u32).trailing_zeros();
        }
        let V::Inst(id) = v else {
            return 0;
        };
        match &self.insts[id as usize].op {
            Op::Bin(Bin::Shl, _, s) => self.int_k(*s).map_or(0, |(_, k)| k.min(32) as u32),
            Op::Bin(Bin::Mul | Bin::And, a, b) => {
                let za = self
                    .int_k(*a)
                    .map_or(0, |(_, k)| (k as u32).trailing_zeros());
                let zb = self
                    .int_k(*b)
                    .map_or(0, |(_, k)| (k as u32).trailing_zeros());
                za.max(zb)
            }
            _ => 0,
        }
    }

    fn is_wave_uniform_handle_index(&self, v: V) -> bool {
        if self.int_k(v).is_some() {
            return true;
        }
        let V::Inst(i) = v else {
            return false;
        };
        let Op::Call(f, _) = &self.insts[i as usize].op else {
            return false;
        };
        self.funcs[*f as usize].name == "dx.op.waveReadLaneFirst.i32"
    }

    fn match_mbcnt_excess_32(&self, v: V) -> Option<V> {
        let V::Inst(idx) = v else {
            return None;
        };
        let Op::Select(cond, t, f) = self.insts[idx as usize].op else {
            return None;
        };
        let V::Inst(ci) = cond else { return None };
        let Op::Cmp(p, x, k) = self.insts[ci as usize].op else {
            return None;
        };
        if self.int_k(k) != Some((32, 32)) {
            return None;
        }
        let is_sub_32 = |sub_v: V| -> bool {
            let V::Inst(si) = sub_v else { return false };
            matches!(
                self.insts[si as usize].op,
                Op::Bin(Bin::Sub, a, b) if a == x && self.int_k(b) == Some((32, 32))
            )
        };
        match p {
            pred::IULT if self.int_k(t) == Some((32, 0)) && is_sub_32(f) => Some(x),
            pred::IUGE if self.int_k(f) == Some((32, 0)) && is_sub_32(t) => Some(x),
            _ => None,
        }
    }
}
