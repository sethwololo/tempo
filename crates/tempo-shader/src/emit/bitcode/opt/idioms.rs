//! Idioms ([`super::IDIOMS`]): what the console code spells out in several
//! instructions and the host has one for. A field of a dword taken by a
//! mask and shifts is one bitfield extract, a count of lanes clamped by
//! hand is one minimum, a read of the lane a wave's ballot names first is a
//! first-lane read, a read of a lane of the thread's quad is a quad read,
//! the difference of two of them is a derivative, a ballot compared with
//! zero is a vote, and a register that only carries float bits from join to
//! join is a float.
//!
//! From vodka `crates/larp-shader/src/emit/bitcode/opt.rs` (`QuadLanePat`,
//! `fold_idiom`, `bitfield_extract`, `match_mbcnt_clamped_32`, `and_mask`,
//! `unary_arg`, `low_ones_width`, `at_least_32`, `countbits_clamp`,
//! `lane_count_pair`, `replace_with_umin`, `quad_lane_pattern`,
//! `is_first_active_lane_wave32`, `quad_float_read`, `quad_difference`,
//! `fold_quad_derivatives`, `fold_bitcast`, `retype_float_joins`), kept in
//! its shape; what vodka switches by `LARP_WAVE32_INTRINSICS` is as it has
//! it by default. Not taken: the half-float round trip, which it folds
//! only with fast math.

use std::collections::{HashMap, HashSet};

use super::super::{
    Attr, Bin, Cast, Const, MdDef, Module, Op, Ty, TypeDef, V, for_each_operand, pred,
};
use super::mask;

/// A lane of the thread's quad, as the console code computes its index: one
/// of the four by its place, or the one across.
#[derive(Clone, Copy, PartialEq, Eq)]
enum QuadLanePat {
    Lane(u32),
    Across(u8),
}

impl Module {
    pub(super) fn match_mbcnt_clamped_32(&self, v: V) -> Option<V> {
        let V::Inst(idx) = v else {
            return None;
        };
        match &self.insts[idx as usize].op {
            Op::Select(cond, t, f) => {
                let V::Inst(ci) = *cond else { return None };
                let Op::Cmp(p, x, k) = self.insts[ci as usize].op else {
                    return None;
                };
                if self.int_k(k) != Some((32, 32)) {
                    return None;
                }
                match p {
                    pred::IUGE if self.int_k(*t) == Some((32, 32)) && *f == x => Some(x),
                    pred::IULT if self.int_k(*f) == Some((32, 32)) && *t == x => Some(x),
                    _ => None,
                }
            }
            Op::Call(f, args) if self.funcs[*f as usize].name == "dx.op.binary.i32" => {
                let [op_v, a, b] = args.as_slice() else {
                    return None;
                };
                if self.int_k(*op_v) != Some((32, 40)) {
                    return None;
                }
                if self.int_k(*b) == Some((32, 32)) {
                    Some(*a)
                } else if self.int_k(*a) == Some((32, 32)) {
                    Some(*b)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub(super) fn fold_bitcast(&mut self, v: V, to: Ty) -> Option<V> {
        let from = self.type_of(v);
        if from == to {
            return Some(v);
        }
        if let Some(&Op::Cast(Cast::Bitcast, x)) = self.op_of(v)
            && self.type_of(x) == to
        {
            return Some(x);
        }
        let V::Const(c) = v else { return None };
        match self.consts[c as usize].1 {
            Const::Int(bits)
                if self.types[to.0 as usize] == TypeDef::Float
                    && self.int_bits(from) == Some(32) =>
            {
                Some(self.f32(bits as u32))
            }
            Const::Float(bits) if self.int_bits(to) == Some(32) => {
                Some(self.int_const(to, i64::from(bits as i32)))
            }
            _ => None,
        }
    }

    pub(super) fn and_mask(&self, v: V, k: u32) -> Option<V> {
        let &Op::Bin(Bin::And, a, b) = self.op_of(v)? else {
            return None;
        };
        [(a, b), (b, a)]
            .into_iter()
            .find_map(|(a, b)| (self.int_k(b) == Some((32, k.into()))).then_some(a))
    }

    pub(super) fn unary_arg(&self, v: V, name: &str, opcode: i64) -> Option<V> {
        let &[code, x] = self.call_args(v, name)? else {
            return None;
        };
        (self.int_value(code) == Some(opcode)).then_some(x)
    }

    fn low_ones_width(&self, v: V) -> Option<V> {
        let &Op::Bin(Bin::Sub, shifted, one) = self.op_of(v)? else {
            return None;
        };
        let &Op::Bin(Bin::Shl, base, n) = self.op_of(shifted)? else {
            return None;
        };
        (self.int_k(one) == Some((32, 1)) && base == one).then_some(n)
    }

    /// The comparison of an unsigned value against 32, with the true side
    /// taken at 32 and above.
    fn at_least_32(&self, test: V) -> Option<V> {
        match *self.op_of(test)? {
            Op::Cmp(pred::IUGE, x, n) | Op::Cmp(pred::IULE, n, x)
                if self.int_k(n) == Some((32, 32)) =>
            {
                Some(x)
            }
            Op::Cmp(pred::IUGT, x, n) | Op::Cmp(pred::IULT, n, x)
                if self.int_k(n) == Some((32, 31)) =>
            {
                Some(x)
            }
            _ => None,
        }
    }

    fn countbits_clamp(&self, bits: V) -> Option<V> {
        let &Op::Select(test, full, partial) = self.op_of(bits)? else {
            return None;
        };
        let x = self.at_least_32(test)?;
        let n = self.low_ones_width(partial)?;
        if self.int_k(full) != Some((32, u32::MAX.into())) {
            return None;
        }
        if self.and_mask(n, 31) == Some(x) || (n == x && self.unsigned_max(x, 32, 6) <= 31) {
            return Some(x);
        }
        // Reuse may have narrowed (x & 63) & 31 to x & 31.
        let base = self.and_mask(x, 63)?;
        (self.and_mask(n, 31) == Some(base)).then_some(x)
    }

    fn lane_count_pair(&self, a: V, b: V) -> Option<V> {
        for (low, high) in [(a, b), (b, a)] {
            let candidate = |low, high| {
                let y = self.match_mbcnt_clamped_32(high)?;
                let &Op::Select(test, zero, sub) = self.op_of(y)? else {
                    return None;
                };
                let &Op::Bin(Bin::Sub, x, n) = self.op_of(sub)? else {
                    return None;
                };
                let clamped = self.match_mbcnt_clamped_32(low) == Some(x);
                if !clamped && !(low == x && self.unsigned_max(x, 32, 6) <= 32) {
                    return None;
                }
                let low_half = match *self.op_of(test)? {
                    Op::Cmp(pred::IULT, v, k) | Op::Cmp(pred::IUGT, k, v) => {
                        v == x && self.int_k(k) == Some((32, 32))
                    }
                    Op::Cmp(pred::IULE, v, k) | Op::Cmp(pred::IUGE, k, v) => {
                        v == x && self.int_k(k) == Some((32, 31))
                    }
                    _ => false,
                };
                (low_half && self.int_k(n) == Some((32, 32)) && self.int_k(zero) == Some((32, 0)))
                    .then_some(x)
            };
            if let Some(x) = candidate(low, high) {
                return Some(x);
            }
        }
        None
    }

    fn replace_with_umin(&mut self, i: u32, x: V, limit: u32, changed: &mut bool) -> Option<V> {
        if self.unsigned_max(x, 32, 8) <= u64::from(limit) {
            return Some(x);
        }
        let ty = self.int(32);
        let ty = self.func_ty(ty, vec![ty; 3]);
        let V::Func(f) = self.function("dx.op.binary.i32", ty, Some(Attr::ReadNone), false) else {
            unreachable!()
        };
        let code = self.i32(40);
        let k = self.i32(limit);
        self.insts[i as usize].op = Op::Call(f, vec![code, x, k]);
        *changed = true;
        None
    }

    /// Recognise the two-instruction forms of a narrow bitfield extract.
    /// Keep the operation in the same block and preserve its i32 result.
    fn bitfield_extract(&mut self, i: u32) -> Option<(u32, u32, V, V)> {
        if self.int_bits(self.insts[i as usize].ty) != Some(32) {
            return None;
        }
        let shift = |v| match self.int_k(v) {
            Some((32, n @ 0..=31)) => Some(n as u32),
            _ => None,
        };
        match self.insts[i as usize].op {
            Op::Bin(Bin::And, a, b) => {
                let (x, bits) = self
                    .int_k(b)
                    .map(|bits| (a, bits))
                    .or_else(|| self.int_k(a).map(|bits| (b, bits)))?;
                let (32, bits) = bits else { return None };
                let width = bits.trailing_ones();
                if !(1..=31).contains(&width) || mask(width) != bits {
                    return None;
                }
                let &Op::Bin(Bin::LShr, value, offset) = self.op_of(x)? else {
                    return None;
                };
                // Unlike a plain shift, Ubfe takes its offset modulo 32.
                (self.unsigned_max(offset, 32, 6) <= 31).then_some((52, width, offset, value))
            }
            Op::Bin(right @ (Bin::LShr | Bin::AShr), x, r) => {
                let &Op::Bin(Bin::Shl, value, l) = self.op_of(x)? else {
                    return None;
                };
                let (l, r) = (shift(l)?, shift(r)?);
                if l == 0 || r < l {
                    return None;
                }
                let opcode = if right == Bin::AShr { 51 } else { 52 };
                Some((opcode, 32 - r, self.i32(r - l), value))
            }
            _ => None,
        }
    }

    fn quad_lane_pattern(&self, lane: V) -> Option<QuadLanePat> {
        let is_lane_idx = |v: V| -> bool {
            self.call_args(v, "dx.op.waveGetLaneIndex")
                .is_some_and(|a| a.first().and_then(|&op| self.int_value(op)) == Some(111))
        };
        let is_quad_base = |v: V| -> bool {
            let Some(&Op::Bin(Bin::And, a, b)) = self.op_of(v) else {
                return false;
            };
            let ok_mask = |v: V| {
                self.int_k(v)
                    .is_some_and(|(bits, k)| bits == 32 && (k == 0xFFFF_FFFC || k == 60 || k == 28))
            };
            (is_lane_idx(a) && ok_mask(b)) || (is_lane_idx(b) && ok_mask(a))
        };
        if is_quad_base(lane) {
            return Some(QuadLanePat::Lane(0));
        }
        let ubfe_quad_pat = |v: V| -> Option<QuadLanePat> {
            let &[op, w, off, src] = self.call_args(v, "dx.op.tertiary.i32")? else {
                return None;
            };
            if self.int_k(op) != Some((32, 52)) || self.int_k(w) != Some((32, 2)) {
                return None;
            }
            let (_, mask_val) = self.int_k(src)?;
            let is_quad_shift = match self.op_of(off)? {
                Op::Bin(Bin::Shl, x, s) if self.int_k(*s) == Some((32, 1)) => {
                    matches!(
                        self.op_of(*x),
                        Some(&Op::Bin(Bin::And, p, q))
                            if (is_lane_idx(p) && self.int_k(q) == Some((32, 3)))
                                || (is_lane_idx(q) && self.int_k(p) == Some((32, 3)))
                    )
                }
                Op::Bin(Bin::And, x, y) => {
                    let is_lane_shl1 = |z: V| {
                        matches!(
                            self.op_of(z),
                            Some(&Op::Bin(Bin::Shl, p, s))
                                if is_lane_idx(p) && self.int_k(s) == Some((32, 1))
                        )
                    };
                    (is_lane_shl1(*x) && self.int_k(*y) == Some((32, 6)))
                        || (is_lane_shl1(*y) && self.int_k(*x) == Some((32, 6)))
                }
                _ => false,
            };
            if !is_quad_shift {
                return None;
            }
            match mask_val & 0xFF {
                177 => Some(QuadLanePat::Across(0)),
                78 => Some(QuadLanePat::Across(1)),
                27 => Some(QuadLanePat::Across(2)),
                0 => Some(QuadLanePat::Lane(0)),
                85 => Some(QuadLanePat::Lane(1)),
                170 => Some(QuadLanePat::Lane(2)),
                255 => Some(QuadLanePat::Lane(3)),
                _ => None,
            }
        };
        match self.op_of(lane)? {
            Op::Bin(Bin::Or | Bin::Add, a, b) => {
                if is_quad_base(*a) {
                    if let Some((32, k)) = self.int_k(*b)
                        && k <= 3
                    {
                        return Some(QuadLanePat::Lane(k as u32));
                    }
                    if let Some(pat) = ubfe_quad_pat(*b) {
                        return Some(pat);
                    }
                }
                if is_quad_base(*b) {
                    if let Some((32, k)) = self.int_k(*a)
                        && k <= 3
                    {
                        return Some(QuadLanePat::Lane(k as u32));
                    }
                    if let Some(pat) = ubfe_quad_pat(*a) {
                        return Some(pat);
                    }
                }
                None
            }
            Op::Bin(Bin::Xor, a, b) => {
                let k = if is_lane_idx(*a) {
                    self.int_k(*b)
                        .and_then(|(bits, k)| (bits == 32).then_some(k))
                } else if is_lane_idx(*b) {
                    self.int_k(*a)
                        .and_then(|(bits, k)| (bits == 32).then_some(k))
                } else {
                    None
                }?;
                match k {
                    1 => Some(QuadLanePat::Across(0)),
                    2 => Some(QuadLanePat::Across(1)),
                    3 => Some(QuadLanePat::Across(2)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn is_first_active_lane_wave32(&self, lane: V) -> bool {
        let mw = crate::emit::lower::host_max_wave();
        if mw == 0 || mw > 32 {
            return false;
        }
        let is_ballot_true_lo = |v: V| -> bool {
            let Some(&Op::Extract(ballot, 0)) = self.op_of(v) else {
                return false;
            };
            let Some(&[op, cond]) = self.call_args(ballot, "dx.op.waveActiveBallot") else {
                return false;
            };
            self.int_value(op) == Some(116) && self.int_k(cond) == Some((1, 1))
        };
        let is_firstbit_lo_of_true_ballot = |v: V| -> Option<V> {
            let lo = self.unary_arg(v, "dx.op.unaryBits.i32", 32)?;
            is_ballot_true_lo(lo).then_some(lo)
        };
        if is_firstbit_lo_of_true_ballot(lane).is_some() {
            return true;
        }
        if let Some(&Op::Select(cond, a, b)) = self.op_of(lane) {
            if let Some(lo) = is_firstbit_lo_of_true_ballot(a)
                && let Some(&Op::Cmp(pred::NE, ca, cb)) = self.op_of(cond)
                && ((ca == lo && self.int_k(cb) == Some((32, 0)))
                    || (cb == lo && self.int_k(ca) == Some((32, 0))))
            {
                return true;
            }
            if let Some(lo) = is_firstbit_lo_of_true_ballot(b)
                && let Some(&Op::Cmp(pred::EQ, ca, cb)) = self.op_of(cond)
                && ((ca == lo && self.int_k(cb) == Some((32, 0)))
                    || (cb == lo && self.int_k(ca) == Some((32, 0))))
            {
                return true;
            }
        }
        false
    }

    pub(super) fn fold_idiom(&mut self, i: u32, uniform: &[bool], changed: &mut bool) -> Option<V> {
        if let Some((opcode, width, offset, value)) = self.bitfield_extract(i) {
            let ty = self.int(32);
            let sig = self.func_ty(ty, vec![ty; 4]);
            let V::Func(f) = self.function("dx.op.tertiary.i32", sig, Some(Attr::ReadNone), false)
            else {
                unreachable!()
            };
            let code = self.i32(opcode);
            let width = self.i32(width);
            self.insts[i as usize].op = Op::Call(f, vec![code, width, offset, value]);
            *changed = true;
            return None;
        }
        if let Op::Bin(Bin::Add, a, b) = self.insts[i as usize].op
            && let Some(x) = self.lane_count_pair(a, b)
        {
            return self.replace_with_umin(i, x, 64, changed);
        }
        let v = V::Inst(i);
        if let Some(bits) = self.unary_arg(v, "dx.op.unaryBits.i32", 31) {
            if let Some((32, bits)) = self.int_k(bits) {
                return Some(self.i32(bits.count_ones()));
            }
            if let Some(x) = self.countbits_clamp(bits) {
                return self.replace_with_umin(i, x, 32, changed);
            }
            let n = self.low_ones_width(bits)?;
            return (self.unsigned_max(n, 32, 6) <= 31).then_some(n);
        }
        if let Some(&[opcode, x, lane]) = self.call_args(v, "dx.op.waveReadLaneAt.i32")
            && self.int_value(opcode) == Some(117)
        {
            if self.is_first_active_lane_wave32(lane) {
                if self.uniform_value(x, uniform) {
                    return Some(x);
                }
                let ty = self.int(32);
                let sig = self.func_ty(ty, vec![ty, ty]);
                let V::Func(f) = self.function(
                    "dx.op.waveReadLaneFirst.i32",
                    sig,
                    Some(Attr::NoUnwind),
                    false,
                ) else {
                    unreachable!()
                };
                let code = self.i32(118);
                self.insts[i as usize].op = Op::Call(f, vec![code, x]);
                *changed = true;
                return None;
            }
            if let Some(qpat) = self.quad_lane_pattern(lane) {
                if self.uniform_value(x, uniform) {
                    return Some(x);
                }
                let i32t = self.int(32);
                match qpat {
                    QuadLanePat::Lane(k) => {
                        let sig = self.func_ty(i32t, vec![i32t, i32t, i32t]);
                        let V::Func(f) = self.function(
                            "dx.op.quadReadLaneAt.i32",
                            sig,
                            Some(Attr::NoUnwind),
                            false,
                        ) else {
                            unreachable!()
                        };
                        let code = self.i32(122);
                        let kk = self.i32(k);
                        self.insts[i as usize].op = Op::Call(f, vec![code, x, kk]);
                        *changed = true;
                        return None;
                    }
                    QuadLanePat::Across(op) => {
                        let i8t = self.int(8);
                        let sig = self.func_ty(i32t, vec![i32t, i32t, i8t]);
                        let V::Func(f) =
                            self.function("dx.op.quadOp.i32", sig, Some(Attr::NoUnwind), false)
                        else {
                            unreachable!()
                        };
                        let code = self.i32(123);
                        let kop = self.i8(op);
                        self.insts[i as usize].op = Op::Call(f, vec![code, x, kop]);
                        *changed = true;
                        return None;
                    }
                }
            }
        }
        if let Op::Cmp(p @ (pred::NE | pred::EQ), a, b) = self.insts[i as usize].op {
            let mw = crate::emit::lower::host_max_wave();
            if mw > 0 && mw <= 32 {
                let ballot_word = if self.int_k(b) == Some((32, 0)) {
                    Some(a)
                } else if self.int_k(a) == Some((32, 0)) {
                    Some(b)
                } else {
                    None
                };
                if let Some(word) = ballot_word
                    && let Some(&Op::Extract(ballot, 0)) = self.op_of(word)
                    && let Some(&[op, cond]) = self.call_args(ballot, "dx.op.waveActiveBallot")
                    && self.int_value(op) == Some(116)
                {
                    let i1t = self.int(1);
                    let i32t = self.int(32);
                    if p == pred::NE {
                        let sig = self.func_ty(i1t, vec![i32t, i1t]);
                        let V::Func(f) =
                            self.function("dx.op.waveAnyTrue", sig, Some(Attr::NoUnwind), false)
                        else {
                            unreachable!()
                        };
                        let code = self.i32(113);
                        self.insts[i as usize].op = Op::Call(f, vec![code, cond]);
                        *changed = true;
                        return None;
                    } else if let Some(inner) = self.bool_not(cond) {
                        let sig = self.func_ty(i1t, vec![i32t, i1t]);
                        let V::Func(f) =
                            self.function("dx.op.waveAllTrue", sig, Some(Attr::NoUnwind), false)
                        else {
                            unreachable!()
                        };
                        let code = self.i32(114);
                        self.insts[i as usize].op = Op::Call(f, vec![code, inner]);
                        *changed = true;
                        return None;
                    }
                }
            }
        }
        if let Some(&[op, cond]) = self.call_args(v, "dx.op.waveAnyTrue")
            && self.int_value(op) == Some(113)
            && let Some((1, k)) = self.int_k(cond)
        {
            return Some(self.bool(k != 0));
        }
        if let Some(&[op, cond]) = self.call_args(v, "dx.op.waveAllTrue")
            && self.int_value(op) == Some(114)
            && let Some((1, k)) = self.int_k(cond)
        {
            return Some(self.bool(k != 0));
        }
        if let Some(&[opcode, x, lane]) = self.call_args(v, "dx.op.waveReadLaneAt.f32")
            && self.int_value(opcode) == Some(117)
        {
            if self.uniform_value(x, uniform) {
                return Some(x);
            }
            if self.is_first_active_lane_wave32(lane) {
                let i32t = self.int(32);
                let f32t = self.float();
                let sig = self.func_ty(f32t, vec![i32t, f32t]);
                let V::Func(f) = self.function(
                    "dx.op.waveReadLaneFirst.f32",
                    sig,
                    Some(Attr::NoUnwind),
                    false,
                ) else {
                    unreachable!()
                };
                let code = self.i32(118);
                self.insts[i as usize].op = Op::Call(f, vec![code, x]);
                *changed = true;
                return None;
            }
            if let Some(qpat) = self.quad_lane_pattern(lane) {
                let i32t = self.int(32);
                let f32t = self.float();
                match qpat {
                    QuadLanePat::Lane(k) => {
                        let sig = self.func_ty(f32t, vec![i32t, f32t, i32t]);
                        let V::Func(f) = self.function(
                            "dx.op.quadReadLaneAt.f32",
                            sig,
                            Some(Attr::NoUnwind),
                            false,
                        ) else {
                            unreachable!()
                        };
                        let code = self.i32(122);
                        let kk = self.i32(k);
                        self.insts[i as usize].op = Op::Call(f, vec![code, x, kk]);
                        *changed = true;
                        return None;
                    }
                    QuadLanePat::Across(op) => {
                        let i8t = self.int(8);
                        let sig = self.func_ty(f32t, vec![i32t, f32t, i8t]);
                        let V::Func(f) =
                            self.function("dx.op.quadOp.f32", sig, Some(Attr::NoUnwind), false)
                        else {
                            unreachable!()
                        };
                        let code = self.i32(123);
                        let kop = self.i8(op);
                        self.insts[i as usize].op = Op::Call(f, vec![code, x, kop]);
                        *changed = true;
                        return None;
                    }
                }
            }
        }
        let uniform_x = self
            .unary_arg(v, "dx.op.waveReadLaneFirst.f32", 118)
            .or_else(|| {
                let &[opcode, x, _] = self
                    .call_args(v, "dx.op.quadReadLaneAt.i32")
                    .or_else(|| self.call_args(v, "dx.op.quadReadLaneAt.f32"))?
                else {
                    return None;
                };
                (self.int_value(opcode) == Some(122)).then_some(x)
            })
            .or_else(|| {
                let &[opcode, x, _] = self
                    .call_args(v, "dx.op.quadOp.i32")
                    .or_else(|| self.call_args(v, "dx.op.quadOp.f32"))?
                else {
                    return None;
                };
                (self.int_value(opcode) == Some(123)).then_some(x)
            });
        if let Some(x) = uniform_x
            && self.uniform_value(x, uniform)
        {
            return Some(x);
        }
        let x = self
            .unary_arg(v, "dx.op.waveReadLaneFirst.i32", 118)
            .or_else(|| {
                let &[opcode, x, _] = self.call_args(v, "dx.op.waveReadLaneAt.i32")? else {
                    return None;
                };
                (self.int_value(opcode) == Some(117)).then_some(x)
            })?;
        self.uniform_value(x, uniform).then_some(x)
    }

    fn quad_float_read(&self, v: V, reads: &HashSet<V>) -> Option<(V, u64)> {
        let &Op::Cast(Cast::Bitcast, read) = self.op_of(v)? else {
            return None;
        };
        if !reads.contains(&read) {
            return None;
        }
        let &[code, x, lane] = self.call_args(read, "dx.op.quadReadLaneAt.i32")? else {
            return None;
        };
        let (32, lane) = self.int_k(lane)? else {
            return None;
        };
        (self.int_value(code) == Some(122)).then_some((x, lane))
    }

    fn quad_difference(&self, i: u32, reads: &HashSet<V>) -> Option<(V, u32, u32)> {
        let inst = &self.insts[i as usize];
        let Op::Bin(Bin::Sub, a, b) = inst.op else {
            return None;
        };
        if self.types[inst.ty.0 as usize] != TypeDef::Float {
            return None;
        }
        let (x, a) = self.quad_float_read(a, reads)?;
        let (y, b) = self.quad_float_read(b, reads)?;
        if x != y {
            return None;
        }
        let opcode = match (a, b) {
            (1, 0) | (3, 2) => 85,
            (2, 0) | (3, 1) => 86,
            _ => return None,
        };
        Some((x, opcode, b as u32))
    }

    pub(super) fn fold_quad_derivatives(&mut self) {
        for block in 0..self.blocks.len() {
            if !self.whole_quad.contains(&block) {
                continue;
            }
            let mut reads = HashSet::new();
            let mut floats = HashMap::new();
            for i in std::mem::take(&mut self.blocks[block].body) {
                if let Some((x, opcode, lane)) = self.quad_difference(i, &reads) {
                    let (float, i32t) = (self.float(), self.int(32));
                    let input = *floats.entry(x).or_insert_with(|| {
                        if let Some(&Op::Cast(Cast::Bitcast, f)) = self.op_of(x)
                            && self.type_of(f) == float
                        {
                            f
                        } else {
                            self.cast(block, Cast::Bitcast, x, float)
                        }
                    });
                    // DXIL coarse derivatives may choose either row or column.
                    // Compute the fine difference, then take it from the named pair.
                    let ty = self.func_ty(float, vec![i32t, float]);
                    let f = self.function("dx.op.unary.f32", ty, Some(Attr::ReadNone), false);
                    let code = self.i32(opcode);
                    let fine = self.call(block, f, vec![code, input]);
                    let ty = self.func_ty(float, vec![i32t, float, i32t]);
                    let V::Func(f) =
                        self.function("dx.op.quadReadLaneAt.f32", ty, Some(Attr::NoUnwind), false)
                    else {
                        unreachable!()
                    };
                    let code = self.i32(122);
                    let lane = self.i32(lane);
                    self.insts[i as usize].op = Op::Call(f, vec![code, fine, lane]);
                } else if let Op::Call(f, _) = self.insts[i as usize].op {
                    match self.funcs[f as usize].name.as_str() {
                        "dx.op.quadReadLaneAt.i32" => {
                            reads.insert(V::Inst(i));
                        }
                        "dx.op.discard" => reads.clear(),
                        _ => {}
                    }
                }
                self.blocks[block].body.push(i);
            }
        }
    }

    /// VGPRs carry float bits through chains of selects and phis, including
    /// back edges. Retype a connected set of joins together when all of its
    /// inputs are float bits and its only external uses cast back to float.
    pub(super) fn retype_float_joins(&mut self) {
        let (float, i32t) = (self.float(), self.int(32));
        let instructions = || {
            self.blocks
                .iter()
                .flat_map(|b| b.phis.iter().chain(&b.body).copied())
        };
        let joins: Vec<_> = instructions()
            .filter(|&i| {
                let inst = &self.insts[i as usize];
                inst.ty == i32t && matches!(inst.op, Op::Phi(_) | Op::Select(..))
            })
            .collect();
        if joins.is_empty() {
            return;
        }
        let mut index = vec![None; self.insts.len()];
        for (n, &i) in joins.iter().enumerate() {
            index[i as usize] = Some(n);
        }
        let join_index = |v: V| match v {
            V::Inst(i) => index[i as usize],
            _ => None,
        };
        let mut neighbors = vec![Vec::new(); joins.len()];
        let mut blocked = vec![false; joins.len()];
        for (n, &i) in joins.iter().enumerate() {
            let mut input = |v| {
                if let Some(m) = join_index(v) {
                    if n != m {
                        neighbors[n].push(m);
                        neighbors[m].push(n);
                    }
                } else if !matches!(v, V::Const(_))
                    && !matches!(self.op_of(v), Some(&Op::Cast(Cast::Bitcast, f))
                        if self.type_of(f) == float)
                {
                    blocked[n] = true;
                }
            };
            match &self.insts[i as usize].op {
                Op::Phi(incoming) => incoming.iter().for_each(|&(v, _)| input(v)),
                &Op::Select(_, a, b) => {
                    input(a);
                    input(b);
                }
                _ => unreachable!(),
            }
        }
        let mut casts = Vec::new();
        let mut block_use = |v| {
            if let Some(n) = join_index(v) {
                blocked[n] = true;
            }
        };
        for i in instructions() {
            let inst = &self.insts[i as usize];
            if let Op::Cast(Cast::Bitcast, v) = inst.op
                && inst.ty == float
                && let Some(n) = join_index(v)
            {
                casts.push((i, n));
            } else if index[i as usize].is_none() {
                for_each_operand(&inst.op, &mut block_use);
            }
        }
        for md in &self.mds {
            if let MdDef::Value(_, v) = *md {
                block_use(v);
            }
        }
        let mut seen = vec![false; joins.len()];
        let mut convert = vec![false; joins.len()];
        let mut repl = vec![None; self.insts.len()];
        for (cast, n) in casts {
            if !seen[n] {
                let mut component = vec![n];
                seen[n] = true;
                let mut cursor = 0;
                while let Some(&m) = component.get(cursor) {
                    cursor += 1;
                    for &next in &neighbors[m] {
                        if !seen[next] {
                            seen[next] = true;
                            component.push(next);
                        }
                    }
                }
                if component.iter().all(|&m| !blocked[m]) {
                    for m in component {
                        convert[m] = true;
                    }
                }
            }
            if convert[n] {
                repl[cast as usize] = Some(V::Inst(joins[n]));
            }
        }
        for (n, &i) in joins.iter().enumerate() {
            if !convert[n] {
                continue;
            }
            let mut op = self.insts[i as usize].op.clone();
            let mut input = |v: V| {
                if join_index(v).is_some() {
                    v
                } else if self.undef_value(v) {
                    self.undef(float)
                } else {
                    self.fold_bitcast(v, float).expect("proved float bits")
                }
            };
            match &mut op {
                Op::Phi(incoming) => incoming.iter_mut().for_each(|(v, _)| *v = input(*v)),
                Op::Select(_, a, b) => {
                    *a = input(*a);
                    *b = input(*b);
                }
                _ => unreachable!(),
            }
            self.insts[i as usize] = super::Inst { ty: float, op };
        }
        self.rewrite_values(&repl);
    }
}
