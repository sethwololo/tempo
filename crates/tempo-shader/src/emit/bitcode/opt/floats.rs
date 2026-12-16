//! Float folds ([`super::FLOATS`]): the rules for float maxima, minima and
//! multiply-adds that hold for every operand, a NaN and a zero of either
//! sign among them. A maximum or minimum of two constants is the constant,
//! one taken again with an operand it already took is the first, two with
//! constants one after the other are one with the constants' own maximum
//! or minimum, a multiply-add of constants is the constant where rounding
//! once and rounding twice give the same bits (and no denormal is among
//! the numbers), and a clamp to [0, 1] or an
//! absolute value taken twice is taken once.
//!
//! A maximum or minimum of DXIL gives the other operand for a NaN and
//! either zero for two zeros of different signs, so no rule here chooses
//! between such zeros: it leaves the choice to an operation that stays.
//!
//! From vodka `crates/larp-shader/src/emit/bitcode/opt.rs` (the rules of
//! `simplify` for `dx.op.binary.f32` and `dx.op.tertiary.f32` that it
//! applies without fast math), kept in its shape. Vodka folds a
//! multiply-add of constants as one rounding; here only where one and two
//! roundings agree, since the host may do either. The two rules for a
//! unary operation taken twice it has under fast math; they are exact.

use super::super::{Module, Op, V};

/// `dx.op.binary.f32`'s FMax and FMin, `dx.op.tertiary.f32`'s FMad and
/// `dx.op.unary.f32`'s FAbs and Saturate.
const FMAX: u64 = 35;
const FMIN: u64 = 36;
const FMAD: u64 = 46;
const FABS: u64 = 6;
const SATURATE: u64 = 7;

/// The maximum (`max`) or minimum of two constants no NaN nor infinity,
/// unless they are zeros of different signs (either is the result then).
fn of_constants(max: bool, a: f32, b: f32) -> Option<f32> {
    if !a.is_finite() || !b.is_finite() || (a == 0.0 && b == 0.0 && a.to_bits() != b.to_bits()) {
        return None;
    }
    Some(if max { a.max(b) } else { a.min(b) })
}

/// A zero or a normal number: what every host computes with alike (one may
/// take a denormal for zero).
fn settled(x: f32) -> bool {
    x == 0.0 || x.is_normal()
}

impl Module {
    /// The operands of `v` when it is the call of `name` with the opcode
    /// `code`.
    fn float_call(&self, v: V, name: &str, code: u64) -> Option<&[V]> {
        let V::Inst(i) = v else { return None };
        let Op::Call(f, args) = &self.insts[i as usize].op else {
            return None;
        };
        (self.funcs[*f as usize].name == name && self.int_k(*args.first()?) == Some((32, code)))
            .then(|| &args[1..])
    }

    /// The value the float call `i` is known to have without it, if any (a
    /// constant or an earlier value). May instead give `i` simpler operands
    /// (`changed` says so).
    pub(super) fn simplify_float(&mut self, i: u32, changed: &mut bool) -> Option<V> {
        let Op::Call(f, ref args) = self.insts[i as usize].op else {
            return None;
        };
        let name = self.funcs[f as usize].name.as_str();
        if name == "dx.op.binary.f32"
            && let [op_v, a, b] = args.as_slice()
            && let Some((32, op_code @ (FMAX | FMIN))) = self.int_k(*op_v)
        {
            let (a, b) = (*a, *b);
            let max = op_code == FMAX;
            if let (Some(ka), Some(kb)) = (self.float_k(a), self.float_k(b))
                && let Some(res) = of_constants(max, ka, kb)
            {
                return Some(self.f32(res.to_bits()));
            }
            // `max(max(x, y), y)` is `max(x, y)`.
            let same_op = |v: V| -> Option<(V, V)> {
                match self.float_call(v, "dx.op.binary.f32", op_code)? {
                    &[va, vb] => Some((va, vb)),
                    _ => None,
                }
            };
            if let Some((ia, ib)) = same_op(a)
                && (ia == b || ib == b)
            {
                return Some(a);
            }
            if let Some((ia, ib)) = same_op(b)
                && (ia == a || ib == a)
            {
                return Some(b);
            }
            // `max(max(x, k1), k2)` is `max(x, max(k1, k2))`.
            for (nested, outer_k_v) in [(a, b), (b, a)] {
                if let Some(k2) = self.float_k(outer_k_v)
                    && let Some((ia, ib)) = same_op(nested)
                {
                    for (inner_x, inner_k_v) in [(ia, ib), (ib, ia)] {
                        if let Some(k1) = self.float_k(inner_k_v)
                            && let Some(merged_k) = of_constants(max, k1, k2)
                        {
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
            return None;
        }
        if name == "dx.op.tertiary.f32"
            && let &[opcode, a, b, c] = args.as_slice()
            && self.int_k(opcode) == Some((32, FMAD))
        {
            if let (Some(ka), Some(kb), Some(kc)) =
                (self.float_k(a), self.float_k(b), self.float_k(c))
                && [ka, kb, kc, ka * kb].into_iter().all(settled)
            {
                let res = ka.mul_add(kb, kc);
                // (A zero's sign follows from the rounding mode unless the
                // product and the addend agree on it.)
                if settled(res)
                    && res.to_bits() == (ka * kb + kc).to_bits()
                    && (res != 0.0
                        || ((ka.is_sign_negative() ^ kb.is_sign_negative())
                            == kc.is_sign_negative()))
                {
                    return Some(self.f32(res.to_bits()));
                }
            }
            return None;
        }
        if name == "dx.op.unary.f32"
            && let &[opcode, a] = args.as_slice()
            && let Some((32, code @ (FABS | SATURATE))) = self.int_k(opcode)
            && self.float_call(a, "dx.op.unary.f32", code).is_some()
        {
            return Some(a);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{Attr, Module, Op, Term, Ty, V};
    use super::super::{DEAD, FLOATS, FOLD};
    use super::*;

    /// DXIL's FMax and FMin: the other operand for a NaN; of two zeros,
    /// `zero` says which (the choice DXIL leaves open).
    fn max_min(max: bool, a: f32, b: f32, zero: bool) -> f32 {
        if a.is_nan() {
            return b;
        }
        if b.is_nan() {
            return a;
        }
        if a == 0.0 && b == 0.0 {
            return if zero { a } else { b };
        }
        if (a > b) == max { a } else { b }
    }

    const VALUES: [f32; 12] = [
        f32::NAN,
        f32::NEG_INFINITY,
        -3.5,
        -1.0,
        -0.0,
        0.0,
        f32::MIN_POSITIVE,
        0.5,
        1.0,
        2.0,
        1.0e30,
        f32::INFINITY,
    ];

    fn same(a: f32, b: f32) -> bool {
        a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
    }

    /// A call of `dx.op.<suffix>` with `opcode` first.
    fn call(m: &mut Module, b: usize, suffix: &str, ret: Ty, opcode: u32, args: &[V]) -> V {
        let i32t = m.int(32);
        let mut params = vec![i32t];
        params.extend(args.iter().map(|&a| m.type_of(a)));
        let fty = m.func_ty(ret, params);
        m.ptr(fty);
        let f = m.function(&format!("dx.op.{suffix}"), fty, Some(Attr::ReadNone), false);
        let mut all = vec![m.i32(opcode)];
        all.extend_from_slice(args);
        m.call(b, f, all)
    }

    /// A module that stores `make`'s value, built from one float it loads,
    /// cleaned up: the stored value and the module.
    fn stored(make: impl Fn(&mut Module, usize, V, Ty) -> V) -> (Module, V) {
        let mut m = Module::default();
        let f32t = m.float();
        let void = m.void();
        let fty = m.func_ty(void, vec![]);
        m.ptr(fty);
        m.function("main", fty, None, true);
        let b = m.new_block();
        let input = m.global("in", f32t, 3);
        let out = m.global("out", f32t, 3);
        let x = m.load(b, input);
        let v = make(&mut m, b, x, f32t);
        m.store(b, out, v);
        m.terminate(b, Term::Ret);
        m.optimise(FOLD | DEAD | FLOATS);
        let stored = m.blocks[b]
            .body
            .iter()
            .find_map(|&i| match m.insts[i as usize].op {
                Op::Store(_, v) => Some(v),
                _ => None,
            })
            .unwrap();
        (m, stored)
    }

    #[test]
    fn nested_maxima_and_minima_with_constants_are_one_for_every_operand() {
        // The rule's arithmetic, over every operand and both zero choices.
        for max in [true, false] {
            for k1 in VALUES {
                for k2 in VALUES {
                    let Some(k) = of_constants(max, k1, k2) else {
                        continue;
                    };
                    for x in VALUES {
                        // Every result the two operations can give, against
                        // every result the one can give.
                        let two: Vec<f32> =
                            [(false, false), (false, true), (true, false), (true, true)]
                                .into_iter()
                                .map(|(z1, z2)| max_min(max, max_min(max, x, k1, z1), k2, z2))
                                .collect();
                        for z in [false, true] {
                            let one = max_min(max, x, k, z);
                            assert!(
                                two.iter().any(|&t| same(t, one)),
                                "max {max}: x {x}, k1 {k1}, k2 {k2}: {one} not among {two:?}"
                            );
                        }
                    }
                }
            }
        }
        // And the module: one call left, with the merged constant.
        for (code, k1, k2, k) in [(35, 1.0f32, 2.0f32, 2.0f32), (36, 1.0, 2.0, 1.0)] {
            let (m, v) = stored(|m, b, x, f32t| {
                let (k1, k2) = (m.f32(k1.to_bits()), m.f32(k2.to_bits()));
                let inner = call(m, b, "binary.f32", f32t, code, &[x, k1]);
                call(m, b, "binary.f32", f32t, code, &[k2, inner])
            });
            let args = m
                .float_call(v, "dx.op.binary.f32", u64::from(code))
                .unwrap();
            assert!(matches!(
                m.insts[match args[0] {
                    V::Inst(i) => i as usize,
                    _ => panic!(),
                }]
                .op,
                Op::Load(_)
            ));
            assert_eq!(m.float_k(args[1]), Some(k));
        }
    }

    #[test]
    fn a_maximum_taken_again_with_its_operand_is_the_first() {
        for max in [true, false] {
            for x in VALUES {
                for y in VALUES {
                    for z1 in [false, true] {
                        let inner = max_min(max, x, y, z1);
                        // The outer one may give `inner` for every pair.
                        assert!(
                            [false, true]
                                .into_iter()
                                .any(|z2| same(max_min(max, inner, y, z2), inner)),
                            "max {max}: {x}, {y}"
                        );
                    }
                }
            }
        }
        let (m, v) = stored(|m, b, x, f32t| {
            let k = m.f32(3.0f32.to_bits());
            let y = call(m, b, "unary.f32", f32t, 6, &[x]);
            let inner = call(m, b, "binary.f32", f32t, 35, &[k, y]);
            call(m, b, "binary.f32", f32t, 35, &[inner, y])
        });
        let args = m.float_call(v, "dx.op.binary.f32", 35).unwrap();
        assert_eq!(m.float_k(args[0]), Some(3.0));
    }

    #[test]
    fn constants_fold_except_zeros_of_two_signs_and_what_is_not_a_number() {
        assert_eq!(of_constants(true, 1.0, 2.0), Some(2.0));
        assert_eq!(of_constants(false, 1.0, 2.0), Some(1.0));
        assert_eq!(
            of_constants(true, -0.0, -0.0).map(f32::to_bits),
            Some((-0.0f32).to_bits())
        );
        assert_eq!(of_constants(true, 0.0, -0.0), None);
        assert_eq!(of_constants(false, f32::NAN, 1.0), None);
        assert_eq!(of_constants(false, f32::INFINITY, 1.0), None);
        let (m, v) = stored(|m, b, _, f32t| {
            let (k1, k2) = (m.f32(1.0f32.to_bits()), m.f32(2.0f32.to_bits()));
            call(m, b, "binary.f32", f32t, 35, &[k1, k2])
        });
        assert_eq!(m.float_k(v), Some(2.0));
        // Zeros of two signs: left to the host.
        let (m, v) = stored(|m, b, _, f32t| {
            let (k1, k2) = (m.f32(0.0f32.to_bits()), m.f32((-0.0f32).to_bits()));
            call(m, b, "binary.f32", f32t, 36, &[k1, k2])
        });
        assert!(m.float_call(v, "dx.op.binary.f32", 36).is_some());
    }

    #[test]
    fn a_multiply_add_of_constants_folds_only_where_one_rounding_and_two_agree() {
        let fold = |a: f32, b: f32, c: f32| {
            let (m, v) = stored(|m, blk, _, f32t| {
                let (a, b, c) = (m.f32(a.to_bits()), m.f32(b.to_bits()), m.f32(c.to_bits()));
                call(m, blk, "tertiary.f32", f32t, 46, &[a, b, c])
            });
            m.float_k(v)
        };
        assert_eq!(fold(2.0, 3.0, 2.0), Some(8.0));
        // 1 + 2^-12 squared is 1 + 2^-11 + 2^-24: minus (1 + 2^-11), the
        // fused result keeps 2^-24, the rounded product loses it.
        let x = 1.0 + f32::EPSILON * 2048.0;
        let c = -(1.0 + f32::EPSILON * 4096.0);
        assert_ne!(x.mul_add(x, c).to_bits(), (x * x + c).to_bits());
        assert_eq!(fold(x, x, c), None);
        // A zero sum's sign depends on the rounding mode.
        assert_eq!(fold(1.0, 1.0, -1.0), None);
        assert_eq!(fold(f32::MAX, 2.0, 0.0), None);
        // A denormal, which a host may take for zero.
        assert_eq!(fold(f32::MIN_POSITIVE, 0.5, 1.0), None);
        assert_eq!(fold(f32::MIN_POSITIVE / 2.0, 2.0, 1.0), None);
    }

    #[test]
    fn a_clamp_or_an_absolute_value_taken_twice_is_taken_once() {
        for code in [6, 7] {
            let (m, v) = stored(|m, b, x, f32t| {
                let once = call(m, b, "unary.f32", f32t, code, &[x]);
                call(m, b, "unary.f32", f32t, code, &[once])
            });
            let args = m.float_call(v, "dx.op.unary.f32", u64::from(code)).unwrap();
            assert!(
                m.float_call(args[0], "dx.op.unary.f32", u64::from(code))
                    .is_none()
            );
        }
        // An absolute value of a clamp stays (not the same operation).
        let (m, v) = stored(|m, b, x, f32t| {
            let once = call(m, b, "unary.f32", f32t, 7, &[x]);
            call(m, b, "unary.f32", f32t, 6, &[once])
        });
        assert!(m.float_call(v, "dx.op.unary.f32", 6).is_some());
    }
}
