//! Tests of the guards, folds, idioms and wave passes ([`super::GUARDS`],
//! [`super::IDIOMS`], [`super::WAVES`]).
//!
//! From vodka `crates/larp-shader/src/emit/bitcode/opt.rs` (its `tests` and
//! `pr3145_tests`), with the passes vodka runs under its `FOLD` named by
//! the bits they have here ([`FOLDS`]).

use super::super::{Attr, Bin, Cast, Module, Op, Term, V, pred};
use super::random_tests::run;
use super::tests::{Kit, calls, instruction, kit, raw};
use super::*;
use crate::emit::shader::Shader;

/// What vodka's `FOLD` runs.
const FOLDS: u32 = FOLD | GUARDS | WAVES;

impl Module {
    /// A call of the operation `dx.op.<suffix>` with `opcode` first, declared on the way.
    #[allow(clippy::too_many_arguments)]
    fn emit_dx_op(
        &mut self,
        block: usize,
        suffix: &str,
        attr: Attr,
        ret: Ty,
        opcode: u32,
        args: &[V],
    ) -> V {
        let i32t = self.int(32);
        let mut params = Vec::with_capacity(args.len() + 1);
        params.push(i32t);
        for &a in args {
            params.push(self.type_of(a));
        }
        let fty = self.func_ty(ret, params);
        self.ptr(fty);
        let fn_v = self.function(&format!("dx.op.{suffix}"), fty, Some(attr), false);
        let mut call_args = Vec::with_capacity(args.len() + 1);
        call_args.push(self.i32(opcode));
        call_args.extend_from_slice(args);
        self.call(block, fn_v, call_args)
    }
}

#[test]
fn guarded_selects_fold_through_shared_arithmetic_in_either_arm() {
    for holds in [true, false] {
        let mut m = Module::default();
        let (entry, left, right) = (m.new_block(), m.new_block(), m.new_block());
        let i32t = m.int(32);
        let ptr = m.global("varying", i32t, 3);
        let x = m.load(entry, ptr);
        let zero = m.i32(0);
        let one = m.i32(1);
        let two = m.i32(2);
        let guard = m.cmp(entry, pred::NE, x, zero);
        let choose_path = m.cmp(entry, pred::IUGT, x, two);
        let inner = m.select(entry, guard, x, one);
        let sum = m.bin(entry, Bin::Add, inner, two);
        m.terminate(entry, Term::CondBr(choose_path, left, right));
        let mut results = Vec::new();
        for (b, op) in [(left, Bin::Mul), (right, Bin::Sub)] {
            let v = m.bin(b, op, sum, x);
            let (yes, no) = if holds { (v, x) } else { (x, v) };
            let result = m.select(b, guard, yes, no);
            m.store(b, ptr, result);
            m.terminate(b, Term::Ret);
            results.push(result);
        }
        let values = [0, 1, 2, 3, 0x8000_0000, u32::MAX];
        let evaluate = |m: &Module| {
            values.map(|x| {
                results
                    .iter()
                    .map(|&v| eval_integer(m, v, x))
                    .collect::<Vec<_>>()
            })
        };
        let expected = evaluate(&m);
        m.optimise(GUARDS | DEAD);

        let chosen = if holds { x } else { one };
        assert!(matches!(instruction(&m, sum), Op::Bin(Bin::Add, v, _) if *v == chosen));
        assert!(matches!(inner, V::Inst(i) if !m.blocks[entry].body.contains(&i)));
        assert_eq!(evaluate(&m), expected);
    }
}

#[test]
fn guarded_selects_preserve_different_demands_effects_and_loop_edges() {
    for consumer in 0..6 {
        let mut s = Shader::new(false);
        let entry = s.entry;
        let ptr = s.m.global("varying", s.t.i32, 3);
        let x = s.m.load(entry, ptr);
        let zero = s.m.i32(0);
        let one = s.m.i32(1);
        let guard = s.m.cmp(entry, pred::NE, x, zero);
        let other_guard = s.m.cmp(entry, pred::SGT, x, one);
        let inner = s.m.select(entry, guard, x, one);
        let sum = s.m.bin(entry, Bin::Add, inner, one);
        let result = s.m.select(entry, guard, sum, x);
        s.m.store(entry, ptr, result);
        let end = match consumer {
            0 => {
                let result = s.m.select(entry, guard, x, sum);
                s.m.store(entry, ptr, result);
                entry
            }
            1 => {
                let result = s.m.select(entry, other_guard, sum, x);
                s.m.store(entry, ptr, result);
                entry
            }
            2 => {
                s.m.store(entry, ptr, sum);
                entry
            }
            3 => {
                let lane = s.op(
                    entry,
                    "waveReadLaneAt.i32",
                    Attr::NoUnwind,
                    s.t.i32,
                    117,
                    &[sum, zero],
                );
                let result = s.m.select(entry, guard, lane, x);
                s.m.store(entry, ptr, result);
                entry
            }
            4 => {
                let float = s.m.cast(entry, Cast::Bitcast, sum, s.t.f32);
                let deriv = s.op(entry, "unary.f32", Attr::ReadNone, s.t.f32, 83, &[float]);
                let bits = s.m.cast(entry, Cast::Bitcast, deriv, s.t.i32);
                let result = s.m.select(entry, guard, bits, x);
                s.m.store(entry, ptr, result);
                entry
            }
            _ => {
                let (header, exit) = (s.m.new_block(), s.m.new_block());
                s.m.terminate(entry, Term::Br(header));
                let p = s.m.phi(header, s.t.i32);
                let next = s.m.select(header, guard, sum, p);
                s.m.set_phi(p, vec![(sum, entry), (next, header)]);
                s.m.terminate(header, Term::CondBr(other_guard, header, exit));
                s.m.store(exit, ptr, p);
                exit
            }
        };
        s.m.terminate(end, Term::Ret);
        s.m.optimise(GUARDS | DEAD);
        assert!(matches!(instruction(&s.m, sum), Op::Bin(Bin::Add, v, _) if *v == inner));
        assert!(matches!(inner, V::Inst(i) if s.m.blocks[entry].body.contains(&i)));
    }
}

fn eval_integer(m: &Module, v: V, input: u32) -> u32 {
    if let Some((_, k)) = m.int_k(v) {
        return k as u32;
    }
    let eval = |v| eval_integer(m, v, input);
    match instruction(m, v) {
        Op::Load(_) => input,
        &Op::Cast(Cast::Bitcast, x) => eval(x),
        &Op::Bin(op, a, b) => {
            let (a, b) = (eval(a), eval(b));
            match op {
                Bin::Add => a.wrapping_add(b),
                Bin::Sub => a.wrapping_sub(b),
                Bin::Mul => a.wrapping_mul(b),
                Bin::And => a & b,
                Bin::Or => a | b,
                Bin::Xor => a ^ b,
                Bin::LShr => a >> b,
                Bin::AShr => ((a as i32) >> b) as u32,
                Bin::Shl => a << b,
                _ => panic!("unexpected binary operation {op:?}"),
            }
        }
        &Op::Cmp(p, a, b) => {
            let (a, b) = (eval(a), eval(b));
            u32::from(match p {
                pred::EQ => a == b,
                pred::NE => a != b,
                pred::IUGE => a >= b,
                pred::IULT => a < b,
                _ => panic!("unexpected comparison {p}"),
            })
        }
        &Op::Select(c, a, b) => eval(if eval(c) != 0 { a } else { b }),
        Op::Call(_, args) => match eval(args[0]) {
            code @ 8..=11 => {
                let f = f32::from_bits(eval(args[1]));
                u32::from(match code {
                    8 => f.is_nan(),
                    9 => f.is_infinite(),
                    10 => f.is_finite(),
                    11 => f.is_normal(),
                    _ => unreachable!(),
                })
            }
            31 => eval(args[1]).count_ones(),
            39 => eval(args[1]).max(eval(args[2])),
            40 => eval(args[1]).min(eval(args[2])),
            op @ (51 | 52) => {
                let offset = eval(args[2]) & 31;
                let width = (eval(args[1]) & 31).min(32 - offset);
                if width == 0 {
                    0
                } else {
                    let mask = (1u32 << width) - 1;
                    let field = (eval(args[3]) >> offset) & mask;
                    if op == 51 && field >> (width - 1) != 0 {
                        field | !mask
                    } else {
                        field
                    }
                }
            }
            code => panic!("unexpected DXIL opcode {code}"),
        },
        op => panic!("unexpected instruction {op:?}"),
    }
}

fn count_low_ones(s: &mut Shader, b: usize, x: V, saturate: bool) -> V {
    let n31 = s.m.i32(31);
    let shift = s.m.bin(b, Bin::And, x, n31);
    let one = s.m.i32(1);
    let shifted = s.m.bin(b, Bin::Shl, one, shift);
    let mut bits = s.m.bin(b, Bin::Sub, shifted, one);
    if saturate {
        let n32 = s.m.i32(32);
        let full = s.m.i32(u32::MAX);
        let test = s.m.cmp(b, pred::IUGE, x, n32);
        bits = s.m.select(b, test, full, bits);
    }
    s.op(b, "unaryBits.i32", Attr::ReadNone, s.t.i32, 31, &[bits])
}

#[test]
fn countbits_lane_masks_fold_at_every_boundary() {
    for bound in [31, 63, 64, u32::MAX] {
        let mut s = Shader::new(false);
        let b = s.entry;
        let ptr = s.m.global("x", s.t.i32, 3);
        let input = s.m.load(b, ptr);
        let x = if bound == u32::MAX {
            input
        } else {
            let max = s.m.i32(bound);
            s.op(b, "binary.i32", Attr::ReadNone, s.t.i32, 40, &[input, max])
        };
        let zero = s.m.i32(0);
        let n32 = s.m.i32(32);
        let sub = s.m.bin(b, Bin::Sub, x, n32);
        let test = s.m.cmp(b, pred::IULT, x, n32);
        let y = s.m.select(b, test, zero, sub);
        let low = count_low_ones(&mut s, b, x, true);
        let high = count_low_ones(&mut s, b, y, true);
        let unsaturated = count_low_ones(&mut s, b, input, false);
        let sum = s.m.bin(b, Bin::Add, high, low);
        s.m.store(b, ptr, low);
        s.m.store(b, ptr, unsaturated);
        s.m.store(b, ptr, sum);
        s.m.terminate(b, Term::Ret);
        s.m.optimise(FOLDS | DEAD | INT_RANGE | IDIOMS);
        let stored: Vec<_> = s.m.blocks[b]
            .body
            .iter()
            .filter_map(|&i| match s.m.insts[i as usize].op {
                Op::Store(_, v) => Some(v),
                _ => None,
            })
            .collect();
        assert!(calls(&s.m, b, "dx.op.unaryBits.i32").is_empty());
        if bound <= 64 {
            assert_eq!(stored[2], x);
        } else {
            assert_eq!(s.m.umin_limit(instruction(&s.m, stored[2])), Some((x, 64)));
        }
        for n in [0, 1, 30, 31, 32, 33, 62, 63, 64, 65, u32::MAX] {
            assert_eq!(eval_integer(&s.m, stored[0], n), n.min(bound).min(32));
            assert_eq!(eval_integer(&s.m, stored[1], n), n & 31);
            assert_eq!(eval_integer(&s.m, stored[2], n), n.min(bound).min(64));
        }
    }
}

#[test]
fn uniform_lane_reads_drop_with_their_ballot_and_helper_fallback() {
    let mut s = Shader::new(true);
    let b = s.entry;
    let i32t = s.t.i32;
    let i1t = s.t.i1;
    let zero = s.m.i32(0);
    let yes = s.m.bool(true);
    let ptr = s.m.global("out", i32t, 3);
    let handle = s.user_data_handle();
    let cb_ty = s.m.named_struct("dx.types.CBufRet.i32", vec![i32t; 4]);
    let cb = s.op(
        b,
        "cbufferLoadLegacy.i32",
        Attr::ReadOnly,
        cb_ty,
        59,
        &[handle, zero],
    );
    let x = s.m.extract(b, cb, 1);
    let handle = s.root_srv_handle(0);
    let loaded = raw(&mut s, b, handle, x, false);
    let loaded = s.m.extract(b, loaded, 0);
    let varied = s.op(b, "waveGetLaneIndex", Attr::ReadOnly, i32t, 111, &[]);
    let four = s.m.named_struct("dx.types.fouri32", vec![i32t; 4]);
    let ballot = s.op(b, "waveActiveBallot", Attr::NoUnwind, four, 116, &[yes]);
    let lo = s.m.extract(b, ballot, 0);
    let hi = s.m.extract(b, ballot, 1);
    let flo = s.op(b, "unaryBits.i32", Attr::ReadNone, i32t, 32, &[lo]);
    let fhi = s.op(b, "unaryBits.i32", Attr::ReadNone, i32t, 32, &[hi]);
    let n32 = s.m.i32(32);
    let fhi = s.m.bin(b, Bin::Add, fhi, n32);
    let in_lo = s.m.cmp(b, pred::NE, lo, zero);
    let in_hi = s.m.cmp(b, pred::NE, hi, zero);
    let any = s.m.bin(b, Bin::Or, in_lo, in_hi);
    let lane = s.m.select(b, in_lo, flo, fhi);
    let lane = s.m.select(b, any, lane, varied);
    let helper = s.op(b, "isHelperLane.i1", Attr::ReadOnly, i1t, 221, &[]);
    for input in [loaded, varied] {
        let first = s.op(
            b,
            "waveReadLaneFirst.i32",
            Attr::NoUnwind,
            i32t,
            118,
            &[input],
        );
        let at = s.op(
            b,
            "waveReadLaneAt.i32",
            Attr::NoUnwind,
            i32t,
            117,
            &[input, lane],
        );
        let picked = s.m.select(b, any, at, first);
        let guarded = s.m.select(b, helper, input, picked);
        s.m.store(b, ptr, guarded);
    }
    s.m.terminate(b, Term::Ret);
    s.m.optimise(FOLDS | DEAD | IDIOMS);
    for (name, opcode) in [
        ("dx.op.waveReadLaneFirst.i32", 118),
        ("dx.op.waveReadLaneAt.i32", 117),
    ] {
        let kept = calls(&s.m, b, name);
        assert_eq!(kept.len(), 1);
        let args = s.m.call_args(kept[0], name).unwrap();
        assert_eq!((s.m.int_value(args[0]), args[1]), (Some(opcode), varied));
    }
    assert_eq!(calls(&s.m, b, "dx.op.waveActiveBallot"), [ballot]);
    assert!(
        s.m.blocks[b]
            .body
            .iter()
            .any(|&i| { matches!(s.m.insts[i as usize].op, Op::Store(_, v) if v == loaded) })
    );
}

#[test]
fn group_id_broadcast_folds_but_a_potentially_mutable_buffer_does_not() {
    let mut s = Shader::new(false);
    let b = s.entry;
    let i32t = s.t.i32;
    let ptr = s.m.global("out", i32t, 3);
    let zero = s.m.i32(0);
    let group = s.op(b, "groupId.i32", Attr::ReadNone, i32t, 94, &[zero]);
    let n128 = s.m.i32(128);
    let x = s.m.bin(b, Bin::Mul, group, n128);
    let broadcast = s.op(b, "waveReadLaneFirst.i32", Attr::NoUnwind, i32t, 118, &[x]);
    s.m.store(b, ptr, broadcast);
    let handle = s.root_uav_handle(0);
    let loaded = raw(&mut s, b, handle, x, false);
    let loaded = s.m.extract(b, loaded, 0);
    let broadcast = s.op(
        b,
        "waveReadLaneFirst.i32",
        Attr::NoUnwind,
        i32t,
        118,
        &[loaded],
    );
    s.m.store(b, ptr, broadcast);
    let one = s.m.i8(1);
    let four = s.m.i32(4);
    let undef = s.m.undef(i32t);
    s.op(
        b,
        "rawBufferStore.i32",
        Attr::NoUnwind,
        s.t.void,
        140,
        &[handle, x, undef, zero, undef, undef, undef, one, four],
    );
    s.m.terminate(b, Term::Ret);
    s.m.optimise(FOLDS | DEAD | IDIOMS);
    assert_eq!(calls(&s.m, b, "dx.op.waveReadLaneFirst.i32"), [broadcast]);
    assert!(
        s.m.blocks[b]
            .body
            .iter()
            .any(|&i| { matches!(s.m.insts[i as usize].op, Op::Store(_, v) if v == x) })
    );
}

#[test]
fn quad_differences_keep_the_exact_pair_and_require_a_whole_pixel_quad() {
    for (pixel, whole, split) in [
        (true, true, false),
        (false, false, false),
        (true, false, false),
        (true, true, true),
    ] {
        let mut s = Shader::new(pixel);
        let b = s.entry;
        let p = s.m.global("out", s.t.f32, 3);
        let f = s.m.load(b, p);
        let x = s.m.cast(b, Cast::Bitcast, f, s.t.i32);
        let lanes = std::array::from_fn::<_, 4, _>(|lane| {
            let lane = s.m.i32(lane as u32);
            let r = s.op(
                b,
                "quadReadLaneAt.i32",
                Attr::NoUnwind,
                s.t.i32,
                122,
                &[x, lane],
            );
            s.m.cast(b, Cast::Bitcast, r, s.t.f32)
        });
        let body = if split {
            let next = s.m.new_block();
            s.m.terminate(b, Term::Br(next));
            next
        } else {
            b
        };
        if whole {
            s.m.mark_whole_quad(b);
            s.m.mark_whole_quad(body);
        }
        let pairs = [(1, 0, 85), (2, 0, 86), (3, 2, 85), (3, 1, 86), (0, 1, 0)];
        for (a, z, _) in pairs {
            let difference = s.m.bin(body, Bin::Sub, lanes[a], lanes[z]);
            s.m.store(body, p, difference);
        }
        s.m.terminate(body, Term::Ret);
        s.m.optimise(FOLDS | DEAD | IDIOMS);
        let broadcast = calls(&s.m, body, "dx.op.quadReadLaneAt.f32");
        if !whole || split {
            assert!(broadcast.is_empty());
            continue;
        }
        assert_eq!(broadcast.len(), 4);
        for (&broadcast, (_, lane, der)) in broadcast.iter().zip(pairs) {
            let &[opcode, fine, pair_lane] =
                s.m.call_args(broadcast, "dx.op.quadReadLaneAt.f32")
                    .unwrap()
            else {
                panic!("expected quad read");
            };
            assert_eq!(s.m.int_value(opcode), Some(122));
            assert_eq!(s.m.int_value(pair_lane), Some(lane as i64));
            let &[opcode, input] = s.m.call_args(fine, "dx.op.unary.f32").unwrap() else {
                panic!("expected derivative");
            };
            assert_eq!(s.m.int_value(opcode), Some(der));
            assert_eq!(input, f);
        }
    }
}

#[test]
fn float_phi_removes_round_trip_bitcasts_and_preserves_integer_consumers() {
    for integer_use in [false, true] {
        let mut m = Module::default();
        let (float, i32t) = (m.float(), m.int(32));
        let entry = m.new_block();
        let above = m.new_block();
        let below = m.new_block();
        let join = m.new_block();
        let floats = m.global("floats", float, 3);
        let ints = m.global("ints", i32t, 3);
        let selector = m.load(entry, ints);
        let zero = m.i32(0);
        let selector = m.cmp(entry, pred::NE, selector, zero);
        m.terminate(entry, Term::CondBr(selector, above, below));
        let f = m.load(above, floats);
        let cast = m.cast(above, Cast::Bitcast, f, i32t);
        let nan = m.i32(0xff80_0001);
        m.terminate(above, Term::Br(join));
        m.terminate(below, Term::Br(join));
        let p = m.phi(join, i32t);
        m.set_phi(p, vec![(cast, above), (nan, below)]);
        let widened = m.cast(join, Cast::Bitcast, p, float);
        m.store(join, floats, widened);
        if integer_use {
            m.store(join, ints, p);
        }
        m.terminate(join, Term::Ret);
        m.optimise(DEAD | IDIOMS);
        let Op::Phi(incoming) = instruction(&m, p) else {
            unreachable!()
        };
        if integer_use {
            assert_eq!(m.type_of(p), i32t);
            assert_eq!(incoming, &[(cast, above), (nan, below)]);
            assert!(m.blocks[above].body.iter().any(|&i| V::Inst(i) == cast));
            assert!(m.blocks[join].body.iter().any(|&i| V::Inst(i) == widened));
        } else {
            assert_eq!(m.type_of(p), float);
            assert_eq!(incoming[0], (f, above));
            assert_eq!(
                m.f32_value(incoming[1].0).map(f32::to_bits),
                Some(0xff80_0001)
            );
            assert!(!m.blocks[above].body.iter().any(|&i| V::Inst(i) == cast));
            assert!(
                matches!(m.insts[m.blocks[join].body[0] as usize].op, Op::Store(_, v) if v == p)
            );
        }
    }
}

#[test]
fn float_join_cycles_preserve_exact_bits_and_propagate_integer_uses() {
    for integer_use in [false, true] {
        let mut m = Module::default();
        let (f32t, i32t) = (m.float(), m.int(32));
        let (entry, header, latch, exit) =
            (m.new_block(), m.new_block(), m.new_block(), m.new_block());
        let floats = m.global("floats", f32t, 3);
        let ints = m.global("ints", i32t, 3);
        let undef = m.undef(i32t);
        let neg_zero = m.i32(0x8000_0000);
        let zero = m.i32(0);
        let f = m.load(entry, floats);
        let bits = m.cast(entry, Cast::Bitcast, f, i32t);
        m.terminate(entry, Term::Br(header));
        let p = m.phi(header, i32t);
        let v = m.load(header, ints);
        let c = m.cmp(header, pred::NE, v, zero);
        m.terminate(header, Term::CondBr(c, latch, exit));
        let s = m.select(latch, c, p, neg_zero);
        let next = m.select(latch, c, s, undef);
        m.set_phi(p, vec![(bits, entry), (next, latch)]);
        if integer_use {
            m.store(latch, ints, s);
        }
        m.terminate(latch, Term::Br(header));
        let narrowed = m.cast(exit, Cast::Bitcast, p, f32t);
        m.store(exit, floats, narrowed);
        let store = V::Inst(*m.blocks[exit].body.last().unwrap());
        m.terminate(exit, Term::Ret);

        m.optimise(DEAD | IDIOMS);

        let expected = if integer_use { i32t } else { f32t };
        for joined in [p, s, next] {
            assert_eq!(m.type_of(joined), expected);
        }
        let Op::Phi(incoming) = instruction(&m, p) else {
            unreachable!()
        };
        let Op::Select(_, _, sign) = *instruction(&m, s) else {
            unreachable!()
        };
        let Op::Select(_, _, missing) = *instruction(&m, next) else {
            unreachable!()
        };
        assert_eq!(incoming[1], (next, latch));
        assert!(m.undef_value(missing));
        assert_eq!(m.type_of(missing), expected);
        if integer_use {
            assert_eq!(incoming[0], (bits, entry));
            assert_eq!(sign, neg_zero);
            assert!(matches!(instruction(&m, store), Op::Store(_, v) if *v == narrowed));
        } else {
            assert_eq!(incoming[0], (f, entry));
            assert_eq!(m.f32_value(sign).unwrap().to_bits(), 0x8000_0000);
            assert!(matches!(instruction(&m, store), Op::Store(_, v) if *v == p));
        }
    }
}

#[test]
fn linear_block_merging_preserves_store_order_and_loop_phi_edges() {
    let mut m = Module::default();
    let i32t = m.int(32);
    let (entry, preheader, header, latch, exit) = (
        m.new_block(),
        m.new_block(),
        m.new_block(),
        m.new_block(),
        m.new_block(),
    );
    let ptr = m.global("memory", i32t, 3);
    let one = m.i32(1);
    let three = m.i32(3);
    let input = m.load(entry, ptr);
    m.store(entry, ptr, one);
    let first = V::Inst(*m.blocks[entry].body.last().unwrap());
    m.terminate(entry, Term::Br(preheader));
    let seed = m.phi(preheader, i32t);
    m.set_phi(seed, vec![(input, entry)]);
    m.store(preheader, ptr, seed);
    let second = V::Inst(*m.blocks[preheader].body.last().unwrap());
    m.terminate(preheader, Term::Br(header));
    let p = m.phi(header, i32t);
    let c = m.cmp(header, pred::NE, p, three);
    m.terminate(header, Term::CondBr(c, latch, exit));
    let next = m.bin(latch, Bin::Add, p, one);
    m.set_phi(p, vec![(seed, preheader), (next, latch)]);
    m.terminate(latch, Term::Br(header));
    m.terminate(exit, Term::Ret);

    m.merge_linear_blocks();

    assert_eq!(m.reached(), [true, false, true, true, true]);
    assert_eq!(
        m.blocks[entry]
            .body
            .iter()
            .copied()
            .map(V::Inst)
            .collect::<Vec<_>>(),
        [input, first, second]
    );
    assert!(matches!(instruction(&m, second), Op::Store(_, v) if *v == input));
    assert!(
        matches!(instruction(&m, p), Op::Phi(incoming) if incoming == &[(input, entry), (next, latch)])
    );
    assert!(matches!(m.blocks[entry].term, Some(Term::Br(to)) if to == header));
    assert!(
        matches!(m.blocks[header].term, Some(Term::CondBr(_, a, b)) if (a, b) == (latch, exit))
    );
}

#[test]
fn bitfield_extract_folds_signed_unsigned_and_bounded_dynamic_offsets() {
    let mut m = Module::default();
    let b = m.new_block();
    let i32t = m.int(32);
    let ptr = m.global("input", i32t, 3);
    let v = m.load(b, ptr);
    let mask31 = m.i32(31);
    let offset = m.bin(b, Bin::And, v, mask31);
    let shifted = m.bin(b, Bin::LShr, v, offset);
    let noncontiguous = m.i32(0x1d);
    let mut cases = vec![(m.bin(b, Bin::And, shifted, noncontiguous), false)];
    for width in 1..=31 {
        let mask = m.i32((1u32 << width) - 1);
        cases.push((m.bin(b, Bin::And, mask, shifted), true));
    }
    let unbounded = m.bin(b, Bin::LShr, v, v);
    let rejected = m.bin(b, Bin::And, unbounded, mask31);
    for l in 1..=31 {
        let sh = m.i32(l);
        let left = m.bin(b, Bin::Shl, v, sh);
        for r in [l - 1, l, 31] {
            let sh = m.i32(r);
            for op in [Bin::AShr, Bin::LShr] {
                cases.push((m.bin(b, op, left, sh), r >= l));
            }
        }
    }
    m.terminate(b, Term::Ret);
    let inputs = [
        0,
        1,
        0xfedc_ba98,
        0x8000_0000,
        0x7fff_ffff,
        0xffff_ffff,
        0x8000_0001,
    ];
    let expected: Vec<_> = cases
        .iter()
        .map(|&(v, _)| inputs.map(|x| eval_integer(&m, v, x)))
        .collect();

    m.optimise(IDIOMS);

    for ((v, folded), expected) in cases.into_iter().zip(expected) {
        assert_eq!(m.call_args(v, "dx.op.tertiary.i32").is_some(), folded);
        assert_eq!(inputs.map(|x| eval_integer(&m, v, x)), expected);
    }
    assert!(matches!(instruction(&m, rejected), Op::Bin(Bin::And, ..)));
}

#[test]
fn retypes_selects_without_fast_math_or_changing_constant_bits() {
    let mut m = Module::default();
    let b = m.new_block();
    let f32t = m.float();
    let i32t = m.int(32);
    let fptr = m.global("floats", f32t, 3);
    let iptr = m.global("ints", i32t, 3);
    let x = m.load(b, fptr);
    let y = m.load(b, fptr);
    let z = m.load(b, iptr);
    let zero = m.i32(0);
    let cond = m.cmp(b, pred::NE, z, zero);
    let xi = m.cast(b, Cast::Bitcast, x, i32t);
    let yi = m.cast(b, Cast::Bitcast, y, i32t);
    let zf = m.cast(b, Cast::Bitcast, z, f32t);
    let both_bits = m.select(b, cond, xi, yi);
    let both = m.cast(b, Cast::Bitcast, both_bits, f32t);
    let signed_zero = m.i32(0x8000_0000);
    let mixed_bits = m.select(b, cond, signed_zero, yi);
    let mixed = m.cast(b, Cast::Bitcast, mixed_bits, f32t);
    let payload = m.f32(0x7fc0_1234);
    let floats = m.select(b, cond, zf, payload);
    let reversed = m.cast(b, Cast::Bitcast, floats, i32t);
    m.store(b, fptr, both);
    m.store(b, fptr, mixed);
    m.store(b, iptr, reversed);
    m.terminate(b, Term::Ret);

    m.optimise(FOLDS | DEAD);

    assert!(matches!(instruction(&m, both), Op::Select(c, a, b) if (*c, *a, *b) == (cond, x, y)));
    assert!(matches!(instruction(&m, mixed), Op::Select(c, a, b)
        if *c == cond && *b == y && m.f32_value(*a).unwrap().to_bits() == 0x8000_0000));
    assert!(matches!(instruction(&m, reversed), Op::Select(c, a, b)
        if *c == cond && *a == z && m.int_k(*b) == Some((32, 0x7fc0_1234))));
    assert!(
        m.blocks[b]
            .body
            .iter()
            .all(|&i| !matches!(m.insts[i as usize].op, Op::Cast(..)))
    );
}

#[test]
fn scaled_integer_guard_requires_the_same_conversion_and_positive_scale() {
    for cast in [Cast::UiToFp, Cast::SiToFp] {
        for passes in [DEAD, FOLDS | DEAD] {
            let mut s = Shader::new(false);
            let b = s.entry;
            let p = s.m.global("bits", s.t.i32, 3);
            let out = s.m.global("out", s.t.f32, 3);
            let raw = s.m.load(b, p);
            let x = s.m.cast(b, cast, raw, s.t.f32);
            let bits = s.m.cast(b, Cast::Bitcast, raw, s.t.f32);
            let zero = s.m.f32(0);
            let neg_zero = s.m.f32((-0.0f32).to_bits());
            let k = s.m.f32((1.0f32 / 255.0).to_bits());
            let check = s.m.cmp(b, pred::OEQ, x, zero);
            let other = s.m.cmp(b, pred::OEQ, zero, bits);
            let mut expected = Vec::new();
            for (test, z, a, bval, safe) in [
                (check, zero, x, k, true),
                (check, zero, k, x, true),
                (other, zero, x, k, false),
                (other, zero, bits, k, false),
                (check, neg_zero, x, k, false),
                (check, zero, x, bits, false),
            ] {
                let product = s.m.bin(b, Bin::Mul, a, bval);
                let guarded = s.m.select(b, test, z, product);
                s.m.store(b, out, guarded);
                expected.push(if safe && passes & FOLDS != 0 {
                    product
                } else {
                    guarded
                });
            }
            for k in [-2.0, -0.0, f32::INFINITY, f32::NAN, f32::from_bits(1)] {
                let scale = s.m.f32(k.to_bits());
                let product = s.m.bin(b, Bin::Mul, x, scale);
                let guarded = s.m.select(b, check, zero, product);
                s.m.store(b, out, guarded);
                expected.push(guarded);
            }
            s.m.terminate(b, Term::Ret);
            s.m.optimise(passes);
            let stored: Vec<_> = s.m.blocks[b]
                .body
                .iter()
                .filter_map(|&i| match s.m.insts[i as usize].op {
                    Op::Store(_, value) => Some(value),
                    _ => None,
                })
                .collect();
            assert_eq!(stored, expected, "{cast:?} passes={passes}");
        }
    }
}

#[test]
fn redundant_barriers_collapse_unless_separated_by_memory_ops() {
    let mut k = kit();
    let i32t = k.m.int(32);
    let void = k.m.void();
    let fty = k.m.func_ty(void, vec![i32t, i32t]);
    k.m.ptr(fty);
    let barrier =
        k.m.function("dx.op.barrier", fty, Some(Attr::NoDuplicate), false);
    let op80 = k.m.i32(80);
    let m9 = k.m.i32(9);
    let m1 = k.m.i32(1);
    let zero = k.m.i32(0);
    k.m.call(k.b, barrier, vec![op80, m1]);
    k.m.call(k.b, barrier, vec![op80, m9]);
    k.m.call(k.b, barrier, vec![op80, m9]);
    k.m.call(k.b, k.writes, vec![zero, zero]);
    k.m.call(k.b, barrier, vec![op80, m9]);
    k.m.terminate(k.b, Term::Ret);
    k.m.optimise(DEAD | WAVES);
    let barriers: Vec<u32> = k.m.blocks[k.b]
        .body
        .iter()
        .filter_map(|&idx| k.m.barrier_mode(idx))
        .collect();
    assert_eq!(barriers, vec![9, 9]);
    k.m.write();
}

#[test]
fn countbits_mask_lt_pair_folds_to_console_lane() {
    let Kit {
        mut m,
        b: entry,
        pure: _,
        reads: _,
        writes,
    } = kit();
    let i32t = m.int(32);
    let fty = m.func_ty(i32t, vec![i32t, i32t]);
    let load_input = m.function("dx.op.loadInput.i32", fty, Some(Attr::ReadNone), false);
    let unary_bits = m.function("dx.op.unaryBits.i32", fty, Some(Attr::ReadNone), false);
    let k63 = m.i32(63);
    let k32 = m.i32(32);
    let k31 = m.i32(31);
    let k1 = m.i32(1);
    let k0 = m.i32(0);
    let km1 = m.i32(u32::MAX);
    let k_cb = m.i32(31);

    let tid = m.call(entry, load_input, vec![k0, k0]);
    let cl = m.bin(entry, Bin::And, tid, k63);
    // Low half mask < cl
    let sh_lo = m.bin(entry, Bin::And, cl, k31);
    let s1_lo = m.bin(entry, Bin::Shl, k1, sh_lo);
    let sub_lo = m.bin(entry, Bin::Sub, s1_lo, k1);
    let uge_lo = m.cmp(entry, pred::IUGE, cl, k32);
    let sel_lo = m.select(entry, uge_lo, km1, sub_lo);
    let cnt_lo = m.call(entry, unary_bits, vec![k_cb, sel_lo]);
    // High half mask < cl
    let ult_cl = m.cmp(entry, pred::IULT, cl, k32);
    let cl_m32 = m.bin(entry, Bin::Sub, cl, k32);
    let below_hi = m.select(entry, ult_cl, k0, cl_m32);
    let sh_hi = m.bin(entry, Bin::And, below_hi, k31);
    let s1_hi = m.bin(entry, Bin::Shl, k1, sh_hi);
    let sub_hi = m.bin(entry, Bin::Sub, s1_hi, k1);
    let uge_hi = m.cmp(entry, pred::IUGE, below_hi, k32);
    let sel_hi = m.select(entry, uge_hi, km1, sub_hi);
    let cnt_hi = m.call(entry, unary_bits, vec![k_cb, sel_hi]);
    let total = m.bin(entry, Bin::Add, cnt_hi, cnt_lo);
    m.call(entry, writes, vec![total, k0]);
    m.terminate(entry, Term::Ret);

    let expected: Vec<_> = [0u32, 1, 17, 31, 32, 45, 63, 64, 127]
        .into_iter()
        .map(|x| run(&m, &[x])[0].1[0])
        .collect();
    m.optimise(ALL);
    let kept: Vec<_> = m.blocks[entry]
        .body
        .iter()
        .filter_map(|&id| match &m.insts[id as usize].op {
            Op::Call(f, _) if m.funcs[*f as usize].name == "dx.op.unaryBits.i32" => Some(id),
            _ => None,
        })
        .collect();
    assert!(
        kept.is_empty(),
        "expected Countbits pair to fold away: {kept:?}"
    );
    for (x, want) in [0u32, 1, 17, 31, 32, 45, 63, 64, 127]
        .into_iter()
        .zip(expected)
    {
        assert_eq!(want, (x & 63) as u64);
        assert_eq!(run(&m, &[x])[0].1[0], want);
    }
}

#[test]
fn bitcast_select_and_guarded_select_chains_collapse() {
    let Kit {
        mut m,
        b: entry,
        pure: _,
        reads,
        writes,
    } = kit();
    let f32t = m.float();
    let i32t = m.int(32);
    let zero_i = m.i32(0);
    let one_i = m.i32(1);
    let half_f = m.f32(0.5f32.to_bits());
    let scale_f = m.f32(2.0f32.to_bits());

    let raw_a = m.call(entry, reads, vec![zero_i, zero_i]);
    let raw_b = m.call(entry, reads, vec![one_i, one_i]);
    let cond = m.cmp(entry, pred::NE, raw_a, zero_i);
    let a_f = m.cast(entry, Cast::Bitcast, raw_a, f32t);
    let sel1_i = m.select(entry, cond, raw_a, zero_i);
    let sel1_f = m.cast(entry, Cast::Bitcast, sel1_i, f32t);
    let sum_f = m.bin(entry, Bin::Add, sel1_f, half_f);
    let sum_i = m.cast(entry, Cast::Bitcast, sum_f, i32t);
    let sel2_i = m.select(entry, cond, sum_i, raw_b);
    let sel2_f = m.cast(entry, Cast::Bitcast, sel2_i, f32t);
    let prod_f = m.bin(entry, Bin::Mul, scale_f, sel2_f);
    let prod_i = m.cast(entry, Cast::Bitcast, prod_f, i32t);
    let final_i = m.select(entry, cond, prod_i, zero_i);
    let _ = a_f;
    m.call(entry, writes, vec![final_i, zero_i]);
    m.terminate(entry, Term::Ret);

    let expected: Vec<_> = [(0u32, 7u32), (1065353216, 99)]
        .into_iter()
        .map(|(a, b)| run(&m, &[a, b])[0].1[0])
        .collect();
    m.optimise(ALL);
    let selects = m.blocks[entry]
        .body
        .iter()
        .filter(|&&id| matches!(m.insts[id as usize].op, Op::Select(..)))
        .count();
    assert_eq!(
        selects, 1,
        "expected intermediate guarded selects to collapse"
    );
    for ((a, b), want) in [(0u32, 7u32), (1065353216, 99)].into_iter().zip(expected) {
        assert_eq!(run(&m, &[a, b])[0].1[0], want);
    }
}

#[test]
fn narrow_guarded_selects_skips_dead_select_sharing_operand_with_live_arm() {
    // Regression test for red smoke / explosions in 6a17862db2c70793:
    // When `outer = select(cond, mid, fallback)` narrows `mid = select(cond, op(v), v)`
    // away (`uses[mid] -> 0`), `drop_dead_uses` drops `uses[v]` from 2 to 1 (its only
    // remaining use is inside the live TRUE arm `op(v)`). Visiting the now-dead `mid`
    // used to see `uses[v] == 1` on `mid`'s false arm and mutate `v = bitcast(sel1)`
    // to the false arm of `sel1`, silently corrupting the live true arm.
    let Kit {
        mut m,
        b: entry,
        pure: _,
        reads,
        writes,
    } = kit();
    let f32t = m.float();
    let i32t = m.int(32);
    let zero_i = m.i32(0);
    let one_i = m.i32(1);
    let two_i = m.i32(2);
    let add_f = m.f32(1.5f32.to_bits());

    let cond_src = m.call(entry, reads, vec![zero_i, zero_i]);
    let new_val = m.call(entry, reads, vec![one_i, one_i]);
    let old_val = m.call(entry, reads, vec![two_i, two_i]);
    let cond = m.cmp(entry, pred::NE, cond_src, zero_i);

    let sel1_i = m.select(entry, cond, new_val, old_val);
    let v_f = m.cast(entry, Cast::Bitcast, sel1_i, f32t);
    let updated_f = m.bin(entry, Bin::Add, v_f, add_f);
    let mid_f = m.select(entry, cond, updated_f, v_f);
    let mid_i = m.cast(entry, Cast::Bitcast, mid_f, i32t);
    let outer_i = m.select(entry, cond, mid_i, zero_i);
    m.call(entry, writes, vec![outer_i, zero_i]);
    m.terminate(entry, Term::Ret);

    let cases = [
        [0u32, 2.0f32.to_bits(), 100.0f32.to_bits()],
        [1u32, 2.0f32.to_bits(), 100.0f32.to_bits()],
        [1u32, 0.25f32.to_bits(), 50.0f32.to_bits()],
    ];
    let expected: Vec<_> = cases.iter().map(|c| run(&m, c)[0].1[0]).collect();

    m.optimise(DEAD | FOLDS | REUSE);

    for (case, want) in cases.iter().zip(expected) {
        assert_eq!(
            run(&m, case)[0].1[0],
            want,
            "dead inner select must not rewrite shared bitcast operand to false arm"
        );
    }
}

#[test]
fn uniform_wave_read_lane_first_folds() {
    let mut m = Module::default();
    let void = m.void();
    let i32t = m.int(32);
    let fty = m.func_ty(void, vec![]);
    m.ptr(fty);
    let main = m.function("main", fty, None, true);
    let entry = m.new_block();
    let k0 = m.i32(0);
    let k5 = m.i32(5);
    let gid = m.emit_dx_op(entry, "groupId.i32", Attr::ReadNone, i32t, 94, &[k0]);
    let scaled = m.bin(entry, Bin::Shl, gid, k5);
    let rd = m.emit_dx_op(
        entry,
        "waveReadLaneFirst.i32",
        Attr::NoUnwind,
        i32t,
        118,
        &[scaled],
    );
    let (_, _, writes, _) = {
        let _ = main;
        let write_ty = m.func_ty(void, vec![i32t, i32t]);
        m.ptr(write_ty);
        let wf = m.function("test.write", write_ty, Some(Attr::NoUnwind), false);
        ((), (), wf, ())
    };
    m.call(entry, writes, vec![rd, k0]);
    m.terminate(entry, Term::Ret);
    m.optimise(ALL);
    assert!(
        !m.blocks[entry].body.iter().any(|&id| {
            matches!(&m.insts[id as usize].op, Op::Call(f, _) if m.funcs[*f as usize].name == "dx.op.waveReadLaneFirst.i32")
        }),
        "uniform waveReadLaneFirst should fold away"
    );
}

#[test]
fn invariant_wave_waterfall_loop_collapses() {
    let Kit {
        mut m,
        b: entry,
        writes,
        ..
    } = kit();
    let i32t = m.int(32);
    let i64t = m.int(64);
    let f32t = m.float();
    let bfalse = m.bool(false);
    let btrue = m.bool(true);
    let k0 = m.i32(0);
    let k1 = m.i32(1);
    let k32 = m.k(i64t, 64, 32);
    let k256 = m.i32(256);
    let h_ty = m.named_struct("dx.types.Handle", vec![i32t]);
    let res_ty = m.named_struct("dx.types.ResRet.f32", vec![f32t, f32t, f32t, f32t, i32t]);
    let coord = m.emit_dx_op(entry, "loadInput.f32", Attr::ReadNone, f32t, 4, &[k0, k0]);
    let d0 = m.emit_dx_op(entry, "loadInput.i32", Attr::ReadNone, i32t, 4, &[k1, k0]);
    let d1 = m.emit_dx_op(entry, "loadInput.i32", Attr::ReadNone, i32t, 4, &[k1, k1]);
    let d2 = m.emit_dx_op(entry, "loadInput.i32", Attr::ReadNone, i32t, 4, &[k0, k1]);
    let d3 = m.emit_dx_op(entry, "loadInput.i32", Attr::ReadNone, i32t, 4, &[k0, k0]);
    let srv = m.emit_dx_op(
        entry,
        "createHandleFromHeap",
        Attr::ReadOnly,
        h_ty,
        218,
        &[k0, k0, bfalse, bfalse],
    );
    let smp = m.emit_dx_op(
        entry,
        "createHandleFromHeap",
        Attr::ReadOnly,
        h_ty,
        218,
        &[k1, btrue, bfalse, bfalse],
    );
    let z0 = m.cast(entry, Cast::ZExt, d0, i64t);
    let z1 = m.cast(entry, Cast::ZExt, d1, i64t);
    let s1 = m.bin(entry, Bin::Shl, z1, k32);
    let p0 = m.bin(entry, Bin::Or, z0, s1);
    let z2 = m.cast(entry, Cast::ZExt, d2, i64t);
    let z3 = m.cast(entry, Cast::ZExt, d3, i64t);
    let s3 = m.bin(entry, Bin::Shl, z3, k32);
    let p1 = m.bin(entry, Bin::Or, z2, s3);

    let hdr = m.new_block();
    let exit = m.new_block();
    m.terminate(entry, Term::Br(hdr));

    let i_phi = m.phi(hdr, i32t);
    let acc0 = m.phi(hdr, i32t);
    let acc1 = m.phi(hdr, i32t);
    let r0 = m.emit_dx_op(
        hdr,
        "waveReadLaneFirst.i32",
        Attr::NoUnwind,
        i32t,
        118,
        &[d0],
    );
    let r1 = m.emit_dx_op(
        hdr,
        "waveReadLaneFirst.i32",
        Attr::NoUnwind,
        i32t,
        118,
        &[d1],
    );
    let r2 = m.emit_dx_op(
        hdr,
        "waveReadLaneFirst.i32",
        Attr::NoUnwind,
        i32t,
        118,
        &[d2],
    );
    let r3 = m.emit_dx_op(
        hdr,
        "waveReadLaneFirst.i32",
        Attr::NoUnwind,
        i32t,
        118,
        &[d3],
    );
    let rz0 = m.cast(hdr, Cast::ZExt, r0, i64t);
    let rz1 = m.cast(hdr, Cast::ZExt, r1, i64t);
    let rs1 = m.bin(hdr, Bin::Shl, rz1, k32);
    let rp0 = m.bin(hdr, Bin::Or, rz0, rs1);
    let eq0 = m.cmp(hdr, pred::EQ, rp0, p0);
    let rz2 = m.cast(hdr, Cast::ZExt, r2, i64t);
    let rz3 = m.cast(hdr, Cast::ZExt, r3, i64t);
    let rs3 = m.bin(hdr, Bin::Shl, rz3, k32);
    let rp1 = m.bin(hdr, Bin::Or, rz2, rs3);
    let eq1 = m.cmp(hdr, pred::EQ, rp1, p1);
    let mcond = m.bin(hdr, Bin::And, eq0, eq1);
    let samp = m.emit_dx_op(
        hdr,
        "sampleLevel.f32",
        Attr::ReadOnly,
        res_ty,
        62,
        &[srv, smp, coord, coord, coord, coord, k0, k0, k0, coord],
    );
    let ex0 = m.extract(hdr, samp, 0);
    let ex1 = m.extract(hdr, samp, 1);
    let b0 = m.cast(hdr, Cast::Bitcast, ex0, i32t);
    let b1 = m.cast(hdr, Cast::Bitcast, ex1, i32t);
    let upd0 = m.select(hdr, mcond, b0, acc0);
    let upd1 = m.select(hdr, mcond, b1, acc1);
    let neg1 = m.bin(hdr, Bin::Xor, eq1, btrue);
    let nomatch = m.select(hdr, eq0, neg1, btrue);
    let i_next = m.bin(hdr, Bin::Add, i_phi, k1);
    let bound = m.cmp(hdr, pred::IULT, i_next, k256);
    let cont = m.bin(hdr, Bin::And, nomatch, bound);
    m.terminate(hdr, Term::CondBr(cont, hdr, exit));
    m.set_phi(i_phi, vec![(k0, entry), (i_next, hdr)]);
    m.set_phi(acc0, vec![(k0, entry), (upd0, hdr)]);
    m.set_phi(acc1, vec![(k1, entry), (upd1, hdr)]);

    let sum = m.bin(exit, Bin::Add, upd0, upd1);
    let _w = m.call(exit, writes, vec![sum, k0]);
    m.terminate(exit, Term::Ret);

    m.optimise(ALL);
    let reached = m.reached();
    assert!(!reached[hdr], "waterfall loop header should be bypassed");
    let has_rlf = (0..m.blocks.len())
        .filter(|&b| reached[b])
        .flat_map(|b| m.blocks[b].body.iter().copied())
        .any(|id| m.wave_rlf_arg(V::Inst(id)).is_some());
    assert!(
        !has_rlf,
        "collapsed waterfall should leave no waveReadLaneFirst"
    );
}

#[test]
fn empty_wave_waterfall_spinloop_collapses() {
    let Kit {
        mut m,
        b: entry,
        writes,
        ..
    } = kit();
    let i32t = m.int(32);
    let k0 = m.i32(0);
    let k1 = m.i32(1);
    let k4096 = m.i32(4096);
    let idx = m.emit_dx_op(entry, "loadInput.i32", Attr::ReadNone, i32t, 4, &[k0, k0]);
    let hdr = m.new_block();
    let exit = m.new_block();
    m.terminate(entry, Term::Br(hdr));

    let i_phi = m.phi(hdr, i32t);
    let rlf = m.emit_dx_op(
        hdr,
        "waveReadLaneFirst.i32",
        Attr::NoUnwind,
        i32t,
        118,
        &[idx],
    );
    let eq = m.cmp(hdr, pred::EQ, rlf, idx);
    let i_next = m.bin(hdr, Bin::Add, i_phi, k1);
    let bound = m.cmp(hdr, pred::IUGE, i_next, k4096);
    let exit_cond = m.bin(hdr, Bin::Or, eq, bound);
    m.terminate(hdr, Term::CondBr(exit_cond, exit, hdr));
    m.set_phi(i_phi, vec![(k0, entry), (i_next, hdr)]);

    let _w = m.call(exit, writes, vec![idx, k0]);
    m.terminate(exit, Term::Ret);

    m.optimise(ALL);
    let reached = m.reached();
    assert!(!reached[hdr], "empty waterfall spinloop should collapse");
}

#[test]
fn folds_add_sub_shift_mask_bfrev_float_ops_and_uniform_heap_nu() {
    let Kit {
        mut m,
        b: entry,
        writes,
        ..
    } = kit();
    let i1t = m.int(1);
    let i32t = m.int(32);
    let f32t = m.float();
    let h_ty = m.named_struct("dx.types.Handle", vec![i32t]);
    let r_ty = m.named_struct("dx.types.ResRet.i32", vec![i32t, i32t, i32t, i32t, i32t]);
    let cbuf_ty = m.named_struct("dx.types.CBufRet.i32", vec![i32t; 4]);
    let k0 = m.i32(0);
    let k1 = m.i32(1);
    let k4 = m.i32(4);
    let k8 = m.i32(8);
    let k16 = m.i32(16);
    let k255 = m.i32(255);
    let k65535 = m.i32(65535);
    let k17336 = m.i32(17336);
    let bfalse = m.bool(false);
    let btrue = m.bool(true);

    let tid = m.emit_dx_op(entry, "threadId.i32", Attr::ReadNone, i32t, 93, &[k0]);
    // (tid + 17336) - 17336 -> tid
    let add_k = m.bin(entry, Bin::Add, tid, k17336);
    let cancel_k = m.bin(entry, Bin::Sub, add_k, k17336);
    // zext(tid < 10) + (tid & 255) <= 256 -> ((x << 16) >> 16) -> x
    let cmp = m.cmp(entry, pred::IULT, cancel_k, k8);
    let z = m.cast(entry, Cast::ZExt, cmp, i32t);
    let lo = m.bin(entry, Bin::And, cancel_k, k255);
    let sum_bounded = m.bin(entry, Bin::Add, z, lo);
    let shl16 = m.bin(entry, Bin::Shl, sum_bounded, k16);
    let lshr16 = m.bin(entry, Bin::LShr, shl16, k16);
    // ((tid << 16) >> 16) & 65535 -> tid & 65535
    let shl_u = m.bin(entry, Bin::Shl, tid, k16);
    let lshr_u = m.bin(entry, Bin::LShr, shl_u, k16);
    let masked = m.bin(entry, Bin::And, lshr_u, k65535);
    // Bfrev(1) -> 0x80000000
    let bfrev = m.emit_dx_op(entry, "unary.i32", Attr::ReadNone, i32t, 30, &[k1]);

    // FMax / FMin / FMad
    let f1 = m.f32(1.0f32.to_bits());
    let f2 = m.f32(2.0f32.to_bits());
    let f3 = m.f32(3.0f32.to_bits());
    let fmax_const = m.emit_dx_op(entry, "binary.f32", Attr::ReadNone, f32t, 35, &[f1, f2]);
    let fmad_const = m.emit_dx_op(
        entry,
        "tertiary.f32",
        Attr::ReadNone,
        f32t,
        46,
        &[f2, f3, fmax_const],
    );
    let f_in = m.cast(entry, Cast::SiToFp, tid, f32t);
    let fmax1 = m.emit_dx_op(entry, "binary.f32", Attr::ReadNone, f32t, 35, &[f_in, f1]);
    let fmax2 = m.emit_dx_op(entry, "binary.f32", Attr::ReadNone, f32t, 35, &[fmax1, f2]);
    let fmin1 = m.emit_dx_op(
        entry,
        "binary.f32",
        Attr::ReadNone,
        f32t,
        36,
        &[fmax2, fmad_const],
    );
    let fmin2 = m.emit_dx_op(
        entry,
        "binary.f32",
        Attr::ReadNone,
        f32t,
        36,
        &[fmin1, fmad_const],
    );
    let f_bits = m.cast(entry, Cast::Bitcast, fmin2, i32t);

    // Uniform heap handle with nonUniformIndex = true -> cleared to false
    let cbuf_h = m.emit_dx_op(
        entry,
        "createHandleFromHeap",
        Attr::ReadNone,
        h_ty,
        218,
        &[k0, bfalse, bfalse],
    );
    let cb_load = m.emit_dx_op(
        entry,
        "cbufferLoadLegacy.i32",
        Attr::ReadOnly,
        cbuf_ty,
        59,
        &[cbuf_h, k0],
    );
    let cb_w = m.extract(entry, cb_load, 0);
    let cb_idx = m.bin(entry, Bin::Add, cb_w, k4);
    let nu_h = m.emit_dx_op(
        entry,
        "createHandleFromHeap",
        Attr::ReadNone,
        h_ty,
        218,
        &[cb_idx, bfalse, btrue],
    );
    let ann = m.emit_dx_op(
        entry,
        "annotateHandle",
        Attr::ReadNone,
        h_ty,
        216,
        &[nu_h, k0],
    );
    let mask1 = m.i8(1);
    let buf = m.emit_dx_op(
        entry,
        "rawBufferLoad.i32",
        Attr::ReadOnly,
        r_ty,
        139,
        &[ann, lshr16, k0, mask1, k4],
    );
    let bw = m.extract(entry, buf, 0);

    let a1 = m.bin(entry, Bin::Add, bw, masked);
    let a2 = m.bin(entry, Bin::Add, a1, bfrev);
    let a3 = m.bin(entry, Bin::Add, a2, f_bits);
    let _w = m.call(entry, writes, vec![a3, k0]);
    m.terminate(entry, Term::Ret);
    let _ = i1t;

    m.optimise(ALL);

    let mut heap_calls = 0usize;
    let mut heap_nu_true = 0usize;
    let mut shl_count = 0usize;
    let mut lshr_count = 0usize;
    let mut bfrev_count = 0usize;
    let mut fmax_count = 0usize;
    let mut fmin_count = 0usize;
    let mut fmad_count = 0usize;
    let mut has_80000000 = false;
    let mut has_17336 = false;
    for &id in &m.blocks[entry].body {
        match &m.insts[id as usize].op {
            Op::Bin(Bin::Shl, _, _) => shl_count += 1,
            Op::Bin(Bin::LShr, _, _) => lshr_count += 1,
            Op::Bin(Bin::Add, _, k) | Op::Bin(Bin::Sub, _, k) => {
                if m.int_k(*k) == Some((32, 0x8000_0000)) {
                    has_80000000 = true;
                }
                if m.int_k(*k) == Some((32, 17336)) {
                    has_17336 = true;
                }
            }
            Op::Call(f, args) => match m.funcs[*f as usize].name.as_str() {
                "dx.op.createHandleFromHeap" => {
                    heap_calls += 1;
                    if args.get(3).is_some_and(|&nu| m.int_k(nu) == Some((1, 1))) {
                        heap_nu_true += 1;
                    }
                }
                "dx.op.unary.i32" => bfrev_count += 1,
                "dx.op.binary.f32" => match m.int_k(args[0]) {
                    Some((32, 35)) => fmax_count += 1,
                    Some((32, 36)) => fmin_count += 1,
                    _ => {}
                },
                "dx.op.tertiary.f32" => fmad_count += 1,
                _ => {}
            },
            _ => {}
        }
    }
    assert!(!has_17336, "17336 add/sub pair should cancel");
    assert_eq!(shl_count, 0, "both shl(16) should fold away");
    assert_eq!(lshr_count, 0, "both lshr(16) should fold away");
    assert_eq!(bfrev_count, 0, "Bfrev(1) should constant fold");
    assert_eq!(fmax_count, 1, "nested FMax should collapse to one");
    assert_eq!(fmin_count, 1, "redundant FMin should collapse to one");
    assert_eq!(fmad_count, 0, "constant FMad should fold");
    assert!(
        has_80000000,
        "folded Bfrev(1) constant 0x80000000 should be used"
    );
    assert!(heap_calls >= 1);
    assert_eq!(
        heap_nu_true, 0,
        "wave-uniform heap handle should clear nonUniformIndex"
    );
}

#[test]
fn select_facts_and_or_pairs_collapse_exec_chains() {
    let Kit {
        mut m,
        b: entry,
        reads,
        writes,
        ..
    } = kit();
    let kt = m.bool(true);
    let kf = m.bool(false);
    let k0 = m.i32(0);
    let k1 = m.i32(1);
    let k2 = m.i32(2);

    let guard = m.call(entry, reads, vec![k0, k1]);
    let a = m.cmp(entry, pred::NE, guard, k0);
    let b = m.cmp(entry, pred::NE, guard, k1);
    let not_b = m.bin(entry, Bin::Xor, b, kt);
    // !a || !b == false on false branch => both `a` and `b` hold.
    let exit_cond = m.select(entry, a, not_b, kt);
    let body = m.new_block();
    let early = m.new_block();
    m.terminate(entry, Term::CondBr(exit_cond, early, body));
    m.terminate(early, Term::Ret);

    let g2 = m.call(body, reads, vec![k1, k0]);
    let p = m.cmp(body, pred::EQ, g2, k0);
    let q = m.cmp(body, pred::EQ, g2, k1);
    let not_q = m.bin(body, Bin::Xor, q, kt);
    // !p && !q == false on false branch => `p || q` holds.
    let pair_cond = m.select(body, p, kf, not_q);
    let inner = m.new_block();
    m.terminate(body, Term::CondBr(pair_cond, early, inner));

    let x = m.call(inner, reads, vec![k2, k0]);
    let flag = m.cmp(inner, pred::EQ, x, k2);
    let and_inner = m.bin(inner, Bin::And, q, flag);
    let sel_or = m.select(inner, p, flag, and_inner);
    let exec_and = m.bin(inner, Bin::And, b, sel_or);
    let exec_final = m.bin(inner, Bin::And, a, exec_and);
    let out = m.select(inner, exec_final, x, k0);
    let _w = m.call(inner, writes, vec![out, k0]);
    m.terminate(inner, Term::Ret);

    m.optimise(ALL);

    let writes_arg = m.blocks[inner]
        .body
        .iter()
        .rev()
        .find_map(|&id| match &m.insts[id as usize].op {
            Op::Call(_, args) => Some(args[0]),
            _ => None,
        })
        .unwrap();
    let V::Inst(si) = writes_arg else {
        panic!("expected select")
    };
    assert!(
        matches!(m.insts[si as usize].op, Op::Select(c, t, f) if c == flag && t == x && f == k0),
        "expected select and or-pair chain to collapse directly to `flag`"
    );
}

#[test]
fn folds_urem_pow2_add_low_mask_umin_cmp0_and_bool_selects() {
    let Kit {
        mut m,
        b: entry,
        writes,
        ..
    } = kit();
    let i1t = m.int(1);
    let i32t = m.int(32);
    let k0 = m.i32(0);
    let kneg1 = m.k(i32t, 32, u64::from(u32::MAX));
    let kneg32 = m.k(i32t, 32, u64::from((-32i32) as u32));
    let k32 = m.i32(32);
    let k4096 = m.i32(4096);
    let bfalse = m.bool(false);
    let btrue = m.bool(true);

    let tid = m.emit_dx_op(entry, "threadId.i32", Attr::ReadNone, i32t, 93, &[k0]);
    let lane = m.emit_dx_op(entry, "waveGetLaneIndex", Attr::ReadNone, i32t, 111, &[]);
    // ((tid & -32) + (lane & 31)) % 32 -> (lane & 31)
    let aligned = m.bin(entry, Bin::And, tid, kneg32);
    let k31 = m.k(i32t, 32, 31);
    let lane_bound = m.bin(entry, Bin::And, lane, k31);
    let sum = m.bin(entry, Bin::Add, aligned, lane_bound);
    let urem = m.bin(entry, Bin::URem, sum, k32);

    // cmp ne (UMin(tid, 4096)), 0 inside known != 0 branch -> folds
    let not_zero = m.cmp(entry, pred::EQ, tid, k0);
    let nz_blk = m.new_block();
    let join = m.new_block();
    m.terminate(entry, Term::CondBr(not_zero, join, nz_blk));

    let umin_z = m.emit_dx_op(
        nz_blk,
        "binary.i32",
        Attr::ReadNone,
        i32t,
        40,
        &[tid, k4096],
    );
    let cmp_umin = m.cmp(nz_blk, pred::NE, umin_z, k0);
    // select(c, -1, 0) == -1 -> c, plus select(c, false, true), select(c, true, x), select(c, x, false)
    let extra_c = m.cmp(nz_blk, pred::IULT, tid, k32);
    let neg_or_zero = m.select(nz_blk, cmp_umin, kneg1, k0);
    let is_neg = m.cmp(nz_blk, pred::EQ, neg_or_zero, kneg1);
    let inv = m.select(nz_blk, is_neg, bfalse, btrue);
    let or_x = m.select(nz_blk, inv, btrue, extra_c);
    let and_x = m.select(nz_blk, or_x, extra_c, bfalse);
    let sel_z = m.cast(nz_blk, Cast::ZExt, and_x, i32t);
    m.terminate(nz_blk, Term::Br(join));

    let phi_b = m.phi(join, i1t);
    m.set_phi(phi_b, vec![(btrue, entry), (and_x, nz_blk)]);
    let phi_res = m.phi(join, i32t);
    m.set_phi(phi_res, vec![(k0, entry), (sel_z, nz_blk)]);
    let out = m.bin(join, Bin::Add, urem, phi_res);
    let _w = m.call(join, writes, vec![out, k0]);
    m.terminate(join, Term::Ret);

    m.optimise(ALL);

    let reached = m.reached();
    for (bi, blk) in m.blocks.iter().enumerate() {
        if !reached[bi] {
            continue;
        }
        for &id in &blk.body {
            assert!(
                !matches!(m.insts[id as usize].op, Op::Bin(Bin::URem, _, _)),
                "URem pow2 should lower to And"
            );
            if matches!(m.insts[id as usize].op, Op::Select(..)) {
                panic!("i1 selects and cmp_umin select should all simplify away");
            }
        }
    }
}

#[test]
fn folds_pow2_udiv_xor_select_unary_bits_and_wave32_ballot() {
    let before = crate::emit::lower::TEST_HOST_WAVE32.replace(Some(true));
    let result = std::panic::catch_unwind(|| {
        let Kit {
            mut m,
            b: entry,
            writes,
            ..
        } = kit();
        let i32t = m.int(32);
        let four = m.named_struct("dx.types.fouri32", vec![i32t; 4]);
        let k0 = m.i32(0);
        let k1 = m.i32(1);
        let k8 = m.i32(8);
        let k32 = m.i32(32);
        let k_dead = m.k(i32t, 32, 0x0000_00F0);
        let btrue = m.bool(true);
        let bfalse = m.bool(false);

        let tid = m.emit_dx_op(entry, "threadId.i32", Attr::ReadNone, i32t, 93, &[k0]);
        let tid2 = m.emit_dx_op(entry, "threadId.i32", Attr::ReadNone, i32t, 93, &[k1]);
        let lane = m.emit_dx_op(entry, "waveGetLaneIndex", Attr::ReadNone, i32t, 111, &[]);
        let lane_uge_32 = m.cmp(entry, pred::IUGE, lane, k32);
        let div8 = m.bin(entry, Bin::UDiv, tid, k8);

        let ballot = m.emit_dx_op(
            entry,
            "waveActiveBallot",
            Attr::NoUnwind,
            four,
            116,
            &[btrue],
        );
        let hi = m.extract(entry, ballot, 1);
        let lo = m.extract(entry, ballot, 0);
        let c = m.cmp(entry, pred::IULT, tid, k32);
        let s0 = m.select(entry, c, k0, lo);
        let s1 = m.select(entry, c, lo, k0);
        let cb0 = m.emit_dx_op(entry, "unaryBits.i32", Attr::ReadNone, i32t, 31, &[s0]);
        let cb1 = m.emit_dx_op(entry, "unaryBits.i32", Attr::ReadNone, i32t, 31, &[s1]);
        let sum_cb = m.bin(entry, Bin::Add, cb0, cb1);
        let any_set = m.cmp(entry, pred::NE, sum_cb, k0);

        let c_neg = m.bin(entry, Bin::Xor, c, btrue);
        let c2 = m.cmp(entry, pred::IULT, tid2, k32);
        let sel_not = m.select(entry, c_neg, bfalse, c2);
        let sel_not_neg = m.bin(entry, Bin::Xor, sel_not, btrue);
        let taut = m.bin(entry, Bin::Or, sel_not, sel_not_neg);

        let fbl0 = m.emit_dx_op(entry, "unaryBits.i32", Attr::ReadNone, i32t, 32, &[k0]);
        let fbl4 = m.emit_dx_op(entry, "unaryBits.i32", Attr::ReadNone, i32t, 32, &[k_dead]);

        let sel_not_i = m.cast(entry, Cast::ZExt, sel_not, i32t);
        let any_set_i = m.cast(entry, Cast::ZExt, any_set, i32t);
        let lane_guard_i = m.select(entry, lane_uge_32, k32, k8);
        let taut_i = m.select(entry, taut, k1, hi);

        let _w0 = m.call(entry, writes, vec![div8, hi]);
        let _w1 = m.call(entry, writes, vec![any_set_i, sel_not_i]);
        let _w2 = m.call(entry, writes, vec![lane_guard_i, taut_i]);
        let _w3 = m.call(entry, writes, vec![fbl0, fbl4]);
        m.terminate(entry, Term::Ret);

        m.optimise(ALL);

        let mut saw_lshr = false;
        let body = &m.blocks[entry].body;
        for &id in body {
            let op = &m.insts[id as usize].op;
            if let Op::Bin(Bin::LShr, _, sh) = op
                && m.int_k(*sh) == Some((32, 3))
            {
                saw_lshr = true;
            }
            assert!(
                !matches!(op, Op::Bin(Bin::UDiv, _, _)),
                "pow2 UDiv should lower to LShr"
            );
            assert!(
                !matches!(op, Op::Extract(_, 1)),
                "Wave32 ballot extract 1 should fold to 0"
            );
            if let Op::Call(f, args) = op
                && m.funcs[*f as usize].name == "dx.op.unaryBits.i32"
            {
                panic!(
                    "all unaryBits (countbits + const FirstbitLo) should fold or be eliminated, found {:?}",
                    args
                );
            }
            assert!(
                !matches!(op, Op::Select(..)),
                "inverted/constant i1 select and lane_uge_32 select should fold"
            );
        }
        assert!(saw_lshr, "div8 should become lshr by 3");
    });
    crate::emit::lower::TEST_HOST_WAVE32.set(before);
    result.unwrap();
}

#[test]
fn wave_uniform_tracks_srv_loads_and_uniform_phis_and_rejects_divergent_phis() {
    let Kit {
        mut m,
        b: entry,
        writes,
        ..
    } = kit();
    let i32t = m.int(32);
    let h_ty = m.named_struct("dx.types.Handle", vec![i32t]);
    let r_ty = m.named_struct("dx.types.ResRet.i32", vec![i32t; 5]);
    let props_ty = m.named_struct("dx.types.ResourceProperties", vec![i32t, i32t]);
    let i8t = m.int(8);
    let k8_0 = m.i8(0);
    let bind_ty = m.named_struct("dx.types.ResBind", vec![i32t, i32t, i32t, i8t]);
    let k0 = m.i32(0);
    let k1 = m.i32(1);
    let k11 = m.i32(11);
    let u_undef = m.undef(i32t);
    let mask1 = m.i8(1);
    let k4 = m.i32(4);
    let k32 = m.i32(32);
    let bfalse = m.bool(false);
    let btrue = m.bool(true);
    let props = m.aggregate(props_ty, &[k11, k0]);
    let bind = m.aggregate(bind_ty, &[k0, k0, k0, k8_0]);

    let gid = m.emit_dx_op(entry, "groupId.i32", Attr::ReadNone, i32t, 94, &[k0]);
    let tid = m.emit_dx_op(entry, "threadId.i32", Attr::ReadNone, i32t, 93, &[k0]);
    let srv_b = m.emit_dx_op(
        entry,
        "createHandleFromBinding",
        Attr::ReadNone,
        h_ty,
        217,
        &[bind, k0, bfalse],
    );
    let srv_h = m.emit_dx_op(
        entry,
        "annotateHandle",
        Attr::ReadNone,
        h_ty,
        216,
        &[srv_b, props],
    );

    // Uniform diamond: uniform groupId branch + uniform SRV rawBufferLoad -> Phi -> uniform heap index.
    let uni_c = m.cmp(entry, pred::NE, gid, k0);
    let u_left = m.new_block();
    let u_right = m.new_block();
    let u_join = m.new_block();
    m.terminate(entry, Term::CondBr(uni_c, u_left, u_right));

    let off_l = m.bin(u_left, Bin::Shl, gid, k4);
    let load_l = m.emit_dx_op(
        u_left,
        "rawBufferLoad.i32",
        Attr::ReadOnly,
        r_ty,
        139,
        &[srv_h, off_l, u_undef, mask1, k4],
    );
    let val_l = m.extract(u_left, load_l, 0);
    m.terminate(u_left, Term::Br(u_join));

    let load_r = m.emit_dx_op(
        u_right,
        "rawBufferLoad.i32",
        Attr::ReadOnly,
        r_ty,
        139,
        &[srv_h, k32, u_undef, mask1, k4],
    );
    let val_r = m.extract(u_right, load_r, 0);
    m.terminate(u_right, Term::Br(u_join));

    let phi_u = m.phi(u_join, i32t);
    m.set_phi(phi_u, vec![(val_l, u_left), (val_r, u_right)]);
    let nu_cleared = m.emit_dx_op(
        u_join,
        "createHandleFromHeap",
        Attr::ReadNone,
        h_ty,
        218,
        &[phi_u, bfalse, btrue],
    );
    let ann_u = m.emit_dx_op(
        u_join,
        "annotateHandle",
        Attr::ReadNone,
        h_ty,
        216,
        &[nu_cleared, props],
    );
    let use_u = m.emit_dx_op(
        u_join,
        "rawBufferLoad.i32",
        Attr::ReadOnly,
        r_ty,
        139,
        &[ann_u, k0, u_undef, mask1, k4],
    );
    let use_u0 = m.extract(u_join, use_u, 0);

    // Divergent diamond: divergent threadId branch joining constant inputs -> Phi must stay non-uniform.
    let div_c = m.cmp(u_join, pred::NE, tid, k0);
    let d_left = m.new_block();
    let d_right = m.new_block();
    let d_join = m.new_block();
    m.terminate(u_join, Term::CondBr(div_c, d_left, d_right));
    m.terminate(d_left, Term::Br(d_join));
    m.terminate(d_right, Term::Br(d_join));

    let phi_d = m.phi(d_join, i32t);
    m.set_phi(phi_d, vec![(k0, d_left), (k1, d_right)]);
    let nu_kept = m.emit_dx_op(
        d_join,
        "createHandleFromHeap",
        Attr::ReadNone,
        h_ty,
        218,
        &[phi_d, bfalse, btrue],
    );
    let ann_d = m.emit_dx_op(
        d_join,
        "annotateHandle",
        Attr::ReadNone,
        h_ty,
        216,
        &[nu_kept, props],
    );
    let use_d = m.emit_dx_op(
        d_join,
        "rawBufferLoad.i32",
        Attr::ReadOnly,
        r_ty,
        139,
        &[ann_d, k0, u_undef, mask1, k4],
    );
    let use_d0 = m.extract(d_join, use_d, 0);
    let _w = m.call(d_join, writes, vec![use_u0, use_d0]);
    m.terminate(d_join, Term::Ret);

    m.optimise(ALL);

    let heap_nu_flag = |b_idx: usize| -> Option<bool> {
        m.blocks[b_idx].body.iter().find_map(|&id| {
            if let Op::Call(f, args) = &m.insts[id as usize].op
                && m.funcs[*f as usize].name == "dx.op.createHandleFromHeap"
                && let Some(&nu) = args.get(3)
                && let Some((1, v)) = m.int_k(nu)
            {
                return Some(v != 0);
            }
            None
        })
    };
    assert_eq!(
        heap_nu_flag(u_join),
        Some(false),
        "uniform SRV + uniform Phi should clear nonUniformIndex"
    );
    assert_eq!(
        heap_nu_flag(d_join),
        Some(true),
        "divergent diamond Phi must keep nonUniformIndex=true"
    );
}

#[test]
fn wave_uniform_and_rlf_fold_collapse_helper_lane_select() {
    let Kit {
        mut m,
        b: entry,
        writes,
        ..
    } = kit();
    let i1t = m.int(1);
    let i32t = m.int(32);
    let k0 = m.i32(0);
    let k1 = m.i32(1);
    let k8 = m.i32(8);

    let lp = m.new_block();
    let exit = m.new_block();
    m.terminate(entry, Term::Br(lp));

    let idx = m.phi(lp, i32t);
    let rlf = m.emit_dx_op(
        lp,
        "waveReadLaneFirst.i32",
        Attr::NoUnwind,
        i32t,
        118,
        &[idx],
    );
    let helper = m.emit_dx_op(lp, "isHelperLane.i1", Attr::ReadNone, i1t, 221, &[]);
    let sel = m.select(lp, helper, idx, rlf);
    let next = m.bin(lp, Bin::Add, sel, k1);
    m.set_phi(idx, vec![(k0, entry), (next, lp)]);
    let done = m.cmp(lp, pred::IULT, next, k8);
    m.terminate(lp, Term::CondBr(done, lp, exit));

    let _w = m.call(exit, writes, vec![next, k0]);
    m.terminate(exit, Term::Ret);

    m.optimise(ALL);

    for b in [entry, lp, exit] {
        for &id in &m.blocks[b].body {
            if let Op::Call(f, _) = &m.insts[id as usize].op {
                let name = &m.funcs[*f as usize].name;
                assert!(
                    !name.starts_with("dx.op.waveReadLaneFirst"),
                    "uniform helper-lane RLF select should fold away, found {name}"
                );
                assert_ne!(
                    name, "dx.op.isHelperLane.i1",
                    "isHelperLane guard should fold away"
                );
            }
        }
    }
}

#[test]
fn reconvergent_divergent_branch_in_loop_preserves_uniform_counter_phi() {
    let Kit {
        mut m,
        b: entry,
        reads,
        writes,
        ..
    } = kit();
    let i1t = m.int(1);
    let i32t = m.int(32);
    let k0 = m.i32(0);
    let k1 = m.i32(1);

    let start = m.emit_dx_op(entry, "waveActiveOp.i32", Attr::NoUnwind, i32t, 119, &[k0]);
    let limit = m.emit_dx_op(entry, "waveActiveOp.i32", Attr::NoUnwind, i32t, 119, &[k1]);
    let hdr = m.new_block();
    let body = m.new_block();
    let arm_t = m.new_block();
    let arm_f = m.new_block();
    let latch = m.new_block();
    let exit = m.new_block();
    m.terminate(entry, Term::Br(hdr));

    let idx = m.phi(hdr, i32t);
    let rlf = m.emit_dx_op(
        hdr,
        "waveReadLaneFirst.i32",
        Attr::NoUnwind,
        i32t,
        118,
        &[idx],
    );
    let helper = m.emit_dx_op(hdr, "isHelperLane.i1", Attr::ReadNone, i1t, 221, &[]);
    let uni_idx = m.select(hdr, helper, idx, rlf);
    let next = m.bin(hdr, Bin::Add, uni_idx, k1);
    let more = m.cmp(hdr, pred::IULT, uni_idx, limit);
    m.terminate(hdr, Term::CondBr(more, body, exit));

    // Divergent if/else diamond inside loop that reconverges cleanly at `latch`.
    let lane_val = m.call(body, reads, vec![uni_idx, k0]);
    let div_cond = m.cmp(body, pred::EQ, lane_val, k0);
    m.terminate(body, Term::CondBr(div_cond, arm_t, arm_f));
    let _wt = m.call(arm_t, writes, vec![uni_idx, k0]);
    m.terminate(arm_t, Term::Br(latch));
    let _wf = m.call(arm_f, writes, vec![uni_idx, k1]);
    m.terminate(arm_f, Term::Br(latch));
    m.terminate(latch, Term::Br(hdr));

    m.set_phi(idx, vec![(start, entry), (next, latch)]);
    m.terminate(exit, Term::Ret);

    m.optimise(ALL);

    for b in [entry, hdr, body, arm_t, arm_f, latch, exit] {
        for &id in &m.blocks[b].body {
            if let Op::Call(f, _) = &m.insts[id as usize].op {
                let name = &m.funcs[*f as usize].name;
                assert!(
                    !name.starts_with("dx.op.waveReadLaneFirst"),
                    "uniform loop counter Phi with reconvergent inner branch should fold {name}"
                );
            }
        }
    }
}

#[test]
fn divergent_cbuffer_load_keeps_wave_read_lane_first() {
    let Kit {
        mut m,
        b: entry,
        writes,
        ..
    } = kit();
    let i32t = m.int(32);
    let cbuf_ty = m.named_struct("dx.types.CBufRet.i32", vec![i32t; 4]);
    let h_ty = m.named_struct("dx.types.Handle", vec![i32t]);
    let k0 = m.i32(0);
    let bfalse = m.bool(false);

    let tid = m.emit_dx_op(entry, "threadId.i32", Attr::ReadNone, i32t, 93, &[k0]);
    let h = m.emit_dx_op(
        entry,
        "createHandleFromHeap",
        Attr::ReadNone,
        h_ty,
        218,
        &[k0, bfalse, bfalse],
    );
    let cb = m.emit_dx_op(
        entry,
        "cbufferLoadLegacy.i32",
        Attr::ReadOnly,
        cbuf_ty,
        59,
        &[h, tid],
    );
    let w0 = m.extract(entry, cb, 0);
    let rlf = m.emit_dx_op(
        entry,
        "waveReadLaneFirst.i32",
        Attr::NoUnwind,
        i32t,
        118,
        &[w0],
    );
    let _w = m.call(entry, writes, vec![rlf, k0]);
    m.terminate(entry, Term::Ret);

    m.optimise(ALL);
    let has_rlf = m.blocks[entry]
        .body
        .iter()
        .any(|&id| m.wave_rlf_arg(V::Inst(id)).is_some());
    assert!(
        has_rlf,
        "divergent cbufferLoadLegacy row must not fold waveReadLaneFirst"
    );
}

#[test]
fn folds_binary_i32_identities_pow2_mul_and_ubfe_of_shl() {
    let mut s = crate::emit::shader::Shader::new(false);
    s.threads = Some([64, 1, 1]);
    let b = s.entry;
    let h_srv = s.root_srv_handle(0);
    let h_uav = s.root_uav_handle(1);
    let undef = s.m.undef(s.t.i32);
    let m1 = s.m.i8(1);
    let m15 = s.m.i8(15);
    let k0 = s.m.i32(0);
    let k4 = s.m.i32(4);
    let k24 = s.m.i32(24);
    let k128 = s.m.i32(128);
    let kmask = s.m.i32(0xFFFC);
    let kmax = s.m.i32(u32::MAX);
    let kimin = s.m.i32(0x8000_0000);
    let kimax = s.m.i32(0x7FFF_FFFF);

    let res_i32 = s.m.named_struct("dx.types.ResRet.i32", vec![s.t.i32; 5]);
    // Load a dynamic base x bounded below MAX_BYTE so Shader::op's MAX_BYTE clamp folds too.
    let r_in = s.op(
        b,
        "rawBufferLoad.i32",
        Attr::ReadOnly,
        res_i32,
        139,
        &[h_srv, k0, undef, m1, k4],
    );
    let raw_x = s.m.extract(b, r_in, 0);
    let x = s.m.bin(b, Bin::And, raw_x, kmask);
    let umax0 = s.op(b, "binary.i32", Attr::ReadNone, s.t.i32, 39, &[k0, x]);
    let umin_max = s.op(b, "binary.i32", Attr::ReadNone, s.t.i32, 40, &[umax0, kmax]);
    let imax_min = s.op(
        b,
        "binary.i32",
        Attr::ReadNone,
        s.t.i32,
        37,
        &[umin_max, kimin],
    );
    let imin_max = s.op(
        b,
        "binary.i32",
        Attr::ReadNone,
        s.t.i32,
        38,
        &[imax_min, kimax],
    );
    // Two adjacent loads at imin_max (= x) and x + 4 should coalesce via WIDE!
    let l0 = s.op(
        b,
        "rawBufferLoad.i32",
        Attr::ReadOnly,
        res_i32,
        139,
        &[h_srv, imin_max, undef, m1, k4],
    );
    let x4 = s.m.bin(b, Bin::Add, x, k4);
    let l1 = s.op(
        b,
        "rawBufferLoad.i32",
        Attr::ReadOnly,
        res_i32,
        139,
        &[h_srv, x4, undef, m1, k4],
    );
    let v0 = s.m.extract(b, l0, 0);
    let v1 = s.m.extract(b, l1, 0);

    // mul(v0, 128) -> shl(v0, 7)
    let prod = s.m.bin(b, Bin::Mul, v0, k128);

    // Ubfe(4, 24, v1 << 24) -> v1 & 15
    let sh = s.m.bin(b, Bin::Shl, v1, k24);
    let ubfe = s.op(
        b,
        "tertiary.i32",
        Attr::ReadNone,
        s.t.i32,
        52,
        &[k4, k24, sh],
    );

    s.op(
        b,
        "rawBufferStore.i32",
        Attr::NoUnwind,
        s.t.void,
        140,
        &[h_uav, k0, undef, prod, ubfe, v0, v1, m15, k4],
    );
    s.m.terminate(b, Term::Ret);

    s.m.optimise(ALL);

    let body = &s.m.blocks[b].body;
    let has_binary_i32 = body.iter().any(|&id| matches!(&s.m.insts[id as usize].op, Op::Call(f, _) if s.m.funcs[*f as usize].name == "dx.op.binary.i32"));
    let has_mul = body
        .iter()
        .any(|&id| matches!(s.m.insts[id as usize].op, Op::Bin(Bin::Mul, _, _)));
    let has_ubfe = body.iter().any(|&id| matches!(&s.m.insts[id as usize].op, Op::Call(f, _) if s.m.funcs[*f as usize].name == "dx.op.tertiary.i32"));
    let raw_loads = body.iter().filter(|&&id| matches!(&s.m.insts[id as usize].op, Op::Call(f, _) if s.m.funcs[*f as usize].name == "dx.op.rawBufferLoad.i32")).count();

    assert!(
        !has_binary_i32,
        "all binary.i32 identity clamps should fold away"
    );
    assert!(!has_mul, "power-of-two mul should strength-reduce to shl");
    assert!(!has_ubfe, "Ubfe(4, 24, x << 24) should fold to x & 15");
    assert_eq!(raw_loads, 2, "initial load + coalesced 2-dword load at x");
}

#[test]
fn select_trees_collapse_and_factor_common_guards() {
    let mut m = Module::default();
    let b = m.new_block();
    let i1t = m.int(1);
    let ptr = m.global("in", i1t, 3);
    let [c1, c2, c3, d, x, y] = std::array::from_fn(|_| m.load(b, ptr));
    let fls = m.bool(false);

    // Two branches with duplicated 2-step `select(c2, select(c1, false, v), v)` guards
    let a1 = m.select(b, c1, fls, x);
    let a2 = m.select(b, c2, a1, x);
    let a3 = m.select(b, c3, a2, x);
    let b1 = m.select(b, c1, fls, y);
    let b2 = m.select(b, c2, b1, y);
    let b3 = m.select(b, c3, b2, y);
    let out = m.select(b, d, a3, b3);
    m.store(b, ptr, out);
    m.terminate(b, Term::Ret);

    m.optimise(DEAD | FOLDS | REUSE);

    let select_count = m.blocks[b]
        .body
        .iter()
        .filter(|&&id| matches!(m.insts[id as usize].op, Op::Select(..)))
        .count();
    // Original had 7 selects; collapsing + factoring leaves only 2 selects:
    // `select(c3 & c2 & c1, false, select(d, x, y))`!
    assert_eq!(
        select_count, 2,
        "7 nested duplicated selects should collapse to 2"
    );
}

#[test]
fn folds_and_of_ubfe() {
    let mut s = crate::emit::shader::Shader::new(false);
    let b = s.entry;
    let ptr_i = s.m.global("in_i", s.t.i32, 3);
    let ptr_f = s.m.global("in_f", s.t.f32, 3);
    let iv = s.m.load(b, ptr_i);
    let fv = s.m.load(b, ptr_f);

    // and(Ubfe(16, 8, iv), 255) -> Ubfe(8, 8, iv)
    let k16 = s.m.i32(16);
    let k8 = s.m.i32(8);
    let k255 = s.m.i32(255);
    let ubfe = s.op(
        b,
        "tertiary.i32",
        Attr::ReadNone,
        s.t.i32,
        52,
        &[k16, k8, iv],
    );
    let masked = s.m.bin(b, Bin::And, ubfe, k255);

    s.m.store(b, ptr_i, masked);
    s.m.store(b, ptr_f, fv);
    s.m.terminate(b, Term::Ret);

    s.m.optimise(DEAD | FOLDS | REUSE);

    assert!(matches!(
        s.m.call_args(masked, "dx.op.tertiary.i32"),
        Some([op, w, off, val]) if s.m.int_value(*op) == Some(52)
            && s.m.int_value(*w) == Some(8)
            && s.m.int_value(*off) == Some(8)
            && *val == iv
    ));
}

#[test]
fn wave_uniform_folds_uniform_read_lane_first_only() {
    let mut s = crate::emit::shader::Shader::new(false);
    let b = s.entry;
    let k0 = s.m.i32(0);
    let h = s.root_cbv_handle(0);
    let cb = s.op(
        b,
        "cbufferLoadLegacy.f32",
        Attr::ReadOnly,
        s.t.cbuf_ret,
        59,
        &[h, k0],
    );
    let uni_f = s.m.extract(b, cb, 0);
    let uni_val = s.m.cast(b, Cast::Bitcast, uni_f, s.t.i32);
    let lane_val = s.op(b, "threadIdInGroup.i32", Attr::ReadNone, s.t.i32, 95, &[k0]);

    let rlf_uni = s.op(
        b,
        "waveReadLaneFirst.i32",
        Attr::NoUnwind,
        s.t.i32,
        118,
        &[uni_val],
    );
    let rlf_div = s.op(
        b,
        "waveReadLaneFirst.i32",
        Attr::NoUnwind,
        s.t.i32,
        118,
        &[lane_val],
    );
    let sum = s.m.bin(b, Bin::Add, rlf_uni, rlf_div);
    let ptr = s.m.global("out", s.t.i32, 3);
    s.m.store(b, ptr, sum);
    s.m.terminate(b, Term::Ret);

    s.m.set_wave_uniform(true, true);
    s.m.optimise_with_profile(DEAD | FOLDS | REUSE, crate::emit::by_hash::OptProfile::Auto);

    let rlfs: Vec<V> = s.m.blocks[b]
        .body
        .iter()
        .copied()
        .filter(|&id| matches!(&s.m.insts[id as usize].op, Op::Call(f, _) if s.m.funcs[*f as usize].name == "dx.op.waveReadLaneFirst.i32"))
        .map(V::Inst)
        .collect();
    assert_eq!(
        rlfs.len(),
        1,
        "uniform waveReadLaneFirst should fold, divergent must stay"
    );
    assert_eq!(rlfs[0], rlf_div);
}

#[test]
fn every_f32_class_mask_matches_the_gcn_bits() {
    use crate::emit::lower::emit_float_class;

    let cases: [&[u32]; 10] = [
        &[0x7f80_0001, 0xffbf_ffff],
        &[0x7fc0_0000, 0xffff_ffff],
        &[0xff80_0000],
        &[0x8080_0000, 0xff7f_ffff],
        &[0x8000_0001, 0x807f_ffff],
        &[0x8000_0000],
        &[0],
        &[1, 0x007f_ffff],
        &[0x0080_0000, 0x7f7f_ffff],
        &[0x7f80_0000],
    ];
    for native in [false, true] {
        let mut s = Shader::new(false);
        let block = s.entry;
        let ptr = s.m.global("bits", s.t.i32, 3);
        let x = s.m.load(block, ptr);
        for mask in 0..=0x3ff {
            let mask_value = s.m.i32(mask | 0xffff_fc00);
            let result = emit_float_class(&mut s, block, x, mask_value, false, native);
            for (class, bits) in cases.iter().enumerate() {
                for &bits in *bits {
                    assert_eq!(
                        eval_integer(&s.m, result, bits),
                        mask >> class & 1,
                        "mask={mask:#05x}, bits={bits:#010x}, native={native}"
                    );
                }
            }
        }
        let special = calls(&s.m, block, "dx.op.isSpecialFloat.f32");
        assert_eq!(special.is_empty(), !native);
    }
}
