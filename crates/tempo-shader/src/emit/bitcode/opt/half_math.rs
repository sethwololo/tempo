//! `TEMPO_F16_MATH`: colour and light math done in 16-bit floats (DXIL's native `half`), where the
//! translator can show that it may be. An experiment, off unless asked for: the title computes in
//! 32 bits nearly everywhere, so every operation this takes loses 13 bits of its result.
//!
//! What is taken: float sums, differences, products, quotients, multiply-adds, maxima, minima,
//! clamps, absolute values, fractions, square roots, dot products, selects and joins whose value has
//! a bound a half holds ([`Module::reach`]: it follows from clamps, integers of few bits, constants
//! and what is made of those), and whose operands have one.
//!
//! What stays in 32 bits: whatever a value goes on into that is a place, a direction or a distance:
//! a sample's coordinates, a ray, a position, a depth or a clip distance, an integer (an index, an
//! address, a packed field), the bits of a float taken as an integer, and all that these are
//! computed from ([`Module::full_width`]).
//!
//! A value that crosses between the two widths costs a conversion, except from and to a packed half
//! (`f16tof32`, `f32tof16`), whose bits it already is. An operation that costs more conversions than
//! it saves, and a group of operations with more than one conversion to two of them, is left as it
//! was ([`Module::prune_halves`]).
//!
//! What there is to gain is little (2026-12-26). In the 64 programs that trace rays, of 145,645 float
//! operations 72 % go into a place, a direction, a distance or a float's bits, 27 % have no bound
//! known, and 749 are taken. Taken boldly, with a bound supposed where none is known, 23,878 are, at
//! 7,624 conversions, of 494,686 instructions. On an RTX 4090, which computes both widths at one
//! rate, with ray tracing at its highest at 3840x2160, these programs took 0.90 to 0.95 ms of a frame
//! of 20.7 ms as they were and 0.93 to 0.99 ms boldly. On a card that computes halves at twice the
//! rate (Turing), 23,878 operations are the time of 11,939 fewer, less the conversions: under one in a
//! hundred of their instructions.

use std::collections::HashMap;

use super::super::{Attr, Bin, Cast, Module, Op, TypeDef, V, for_each_operand, map_operands};

/// A half's greatest number is just under 2^16; one power is left for rounding and sums.
const REACH: f32 = 14.0;
/// The smallest magnitude a half holds whole: 2^-14.
const LEAST: f32 = 6.103_515_6e-5;

/// What [`Module::halve`] did in a program, for a census.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Halved {
    /// Float operations of the kinds it takes.
    pub floats: u32,
    /// Of them: computed into a place, a direction or a distance; with no bound known.
    pub full: u32,
    pub unbound: u32,
    /// Done in 16 bits, and the conversions that costs.
    pub done: u32,
    pub conversions: u32,
}

thread_local! {
    static HALVED: std::cell::Cell<Halved> = const { std::cell::Cell::new(Halved { floats: 0, full: 0, unbound: 0, done: 0, conversions: 0 }) };
}

/// What [`Module::halve`] did on this thread since the last call.
pub(crate) fn take_halved() -> Halved {
    HALVED.take()
}

/// The opcodes of `dx.op.unary.f32` taken: absolute value, clamp to [0, 1], fraction, square root.
const UNARY: [i64; 4] = [6, 7, 22, 24];

impl Module {
    fn is_f32(&self, v: V) -> bool {
        matches!(self.types[self.type_of(v).0 as usize], TypeDef::Float)
    }

    /// Does the math that may be in 16 bits there. The last pass: no other knows a half.
    /// `bold`: a value no bound is known of is taken to fit as well, which nothing says: an infinity
    /// where it does not.
    pub(crate) fn halve(&mut self, bold: bool) -> Halved {
        let (order, _, _) = self.analyze();
        let live = self.live();
        let code: Vec<(usize, u32)> = order
            .iter()
            .flat_map(|&b| {
                let blk = &self.blocks[b];
                blk.phis.iter().chain(&blk.body).map(move |&i| (b, i))
            })
            .filter(|&(_, i)| live[i as usize])
            .collect();
        let full = self.full_width(&code);
        let mut reach: Vec<Option<f32>> = vec![None; self.insts.len()];
        let mut did = Halved::default();
        let mut taken = vec![false; self.insts.len()];
        for &(_, i) in &code {
            let v = V::Inst(i);
            if !self.is_f32(v) {
                continue;
            }
            reach[i as usize] = self.reach(i, &reach);
            if !self.half_kind(i) {
                continue;
            }
            did.floats += 1;
            if full[i as usize] {
                did.full += 1;
                continue;
            }
            let fits = |v: V| match self.f32_value(v) {
                Some(k) => k == 0.0 || (LEAST..32768.0).contains(&k.abs()),
                None => match v {
                    V::Inst(j) => reach[j as usize].map_or(bold, |r| r <= REACH),
                    _ => false,
                },
            };
            let mut whole = fits(v);
            for_each_operand(&self.insts[i as usize].op, |x| {
                whole &= !self.is_f32(x) || fits(x)
            });
            taken[i as usize] = whole;
            did.unbound += u32::from(!whole);
        }
        self.prune_halves(&code, &mut taken);
        if taken.contains(&true) {
            did.conversions = self.rewrite_halves(&code, &taken);
            did.done = taken.iter().filter(|&&t| t).count() as u32;
            // (The 32-bit form of an operation that is in 16 bits everywhere.)
            self.drop_unused_functions();
        }
        HALVED.set(did);
        did
    }

    /// Whether `i` is an operation [`Self::halve`] takes, of 32-bit floats.
    fn half_kind(&self, i: u32) -> bool {
        match &self.insts[i as usize].op {
            Op::Bin(Bin::Add | Bin::Sub | Bin::Mul | Bin::SDiv, ..)
            | Op::Select(..)
            | Op::Phi(_) => true,
            Op::Call(f, args) => match self.funcs[*f as usize].name.as_str() {
                "dx.op.unary.f32" => args
                    .first()
                    .and_then(|&c| self.int_value(c))
                    .is_some_and(|c| UNARY.contains(&c)),
                "dx.op.binary.f32" | "dx.op.tertiary.f32" | "dx.op.dot2.f32" | "dx.op.dot3.f32"
                | "dx.op.dot4.f32" => true,
                _ => false,
            },
            _ => false,
        }
    }

    /// The instructions whose value goes on, through any arithmetic, into what must stay in 32 bits.
    fn full_width(&self, code: &[(usize, u32)]) -> Vec<bool> {
        let mut full = self.strict_fp_cone();
        let mut work: Vec<u32> = (0..full.len() as u32)
            .filter(|&i| full[i as usize])
            .collect();
        for &(_, i) in code {
            let reads = match &self.insts[i as usize].op {
                Op::Cast(Cast::FpToUi | Cast::FpToSi | Cast::Bitcast, _) => true,
                Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) => true,
                Op::Call(f, _) => {
                    let name = self.funcs[*f as usize].name.as_str();
                    // (What only goes out of the program, or is one of the float operations.)
                    !(name == "dx.op.legacyF32ToF16"
                        || name.starts_with("dx.op.textureStore")
                        || name.starts_with("dx.op.storeOutput.")
                        || name.starts_with("dx.op.unary.")
                        || name.starts_with("dx.op.binary.")
                        || name.starts_with("dx.op.tertiary.")
                        || name.starts_with("dx.op.dot"))
                }
                _ => false,
            };
            if !reads {
                continue;
            }
            for_each_operand(&self.insts[i as usize].op, |x| {
                if let V::Inst(j) = x
                    && self.is_f32(x)
                    && !std::mem::replace(&mut full[j as usize], true)
                {
                    work.push(j);
                }
            });
        }
        while let Some(i) = work.pop() {
            for_each_operand(&self.insts[i as usize].op, |x| {
                if let V::Inst(j) = x
                    && self.is_f32(x)
                    && !std::mem::replace(&mut full[j as usize], true)
                {
                    work.push(j);
                }
            });
        }
        full
    }

    /// A power of two the magnitude of the float `i`, a number, does not pass; `known`: those of the
    /// instructions before it.
    fn reach(&self, i: u32, known: &[Option<f32>]) -> Option<f32> {
        let of = |v: V| match self.f32_value(v) {
            Some(k) => k.is_finite().then(|| k.abs().max(1e-30).log2().ceil()),
            None => match v {
                V::Inst(j) => known[j as usize],
                _ => None,
            },
        };
        let own = match &self.insts[i as usize].op {
            Op::Cast(Cast::UiToFp, x) => {
                Some((self.unsigned_max(*x, 32, 6) as f32).max(1.0).log2().ceil())
            }
            Op::Bin(Bin::Mul, a, b) => of(*a).zip(of(*b)).map(|(a, b)| a + b),
            Op::Bin(Bin::Add | Bin::Sub, a, b) => of(*a).zip(of(*b)).map(|(a, b)| a.max(b) + 1.0),
            Op::Select(_, a, b) => of(*a).zip(of(*b)).map(|(a, b)| a.max(b)),
            Op::Phi(incoming) => incoming
                .iter()
                .try_fold(f32::MIN, |most, &(x, _)| Some(most.max(of(x)?))),
            Op::Call(f, args) => {
                let code = args.first().and_then(|&c| self.int_value(c));
                match (
                    self.funcs[*f as usize].name.as_str(),
                    code,
                    args.get(1..).unwrap_or(&[]),
                ) {
                    ("dx.op.unary.f32", Some(7), _) => Some(0.0),
                    ("dx.op.unary.f32", Some(6), &[x]) => of(x),
                    ("dx.op.unary.f32", Some(12 | 13 | 22), &[x]) => of(x).map(|_| 0.0),
                    ("dx.op.unary.f32", Some(24), &[x]) => of(x).map(|r| (r / 2.0).ceil().max(0.0)),
                    ("dx.op.binary.f32", _, &[a, b]) => of(a).zip(of(b)).map(|(a, b)| a.max(b)),
                    ("dx.op.tertiary.f32", Some(46), &[a, b, c]) => of(a)
                        .zip(of(b))
                        .zip(of(c))
                        .map(|((a, b), c)| (a + b).max(c) + 1.0),
                    (name, _, terms) if name.starts_with("dx.op.dot") => {
                        let half = terms.len() / 2;
                        (0..half)
                            .try_fold(f32::MIN, |most, k| {
                                Some(most.max(of(terms[k])? + of(terms[half + k])?))
                            })
                            .map(|r| r + 2.0)
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        let own = own.filter(|&r| r < 126.0);
        own.or_else(|| self.bounded(V::Inst(i), 6))
    }

    /// Whether `v`'s bits are a half's already: widened from one.
    fn widened(&self, v: V) -> Option<V> {
        let &[_, bits] = self.call_args(v, "dx.op.legacyF16ToF32")? else {
            return None;
        };
        Some(bits)
    }

    /// Leaves out of `taken` what costs more conversions than it saves, by itself and by group.
    fn prune_halves(&self, code: &[(usize, u32)], taken: &mut [bool]) {
        let mut users: HashMap<u32, Vec<u32>> = HashMap::new();
        for &(_, i) in code {
            for_each_operand(&self.insts[i as usize].op, |x| {
                if let V::Inst(j) = x
                    && self.is_f32(x)
                {
                    users.entry(j).or_default().push(i);
                }
            });
        }
        let none = Vec::new();
        let users = |i: u32| users.get(&i).unwrap_or(&none);
        let widens = |i: u32, taken: &[bool]| {
            users(i).iter().any(|&u| {
                !taken[u as usize] && self.call_args(V::Inst(u), "dx.op.legacyF32ToF16").is_none()
            })
        };
        let narrows = |v: V, taken: &[bool]| match v {
            V::Inst(j) => !taken[j as usize] && self.widened(v).is_none(),
            _ => false,
        };
        loop {
            let mut fewer = false;
            for &(_, i) in code.iter().rev() {
                if !taken[i as usize] {
                    continue;
                }
                let mut cost = f32::from(u8::from(widens(i, taken)));
                for_each_operand(&self.insts[i as usize].op, |x| {
                    let V::Inst(j) = x else { return };
                    if self.is_f32(x) && narrows(x, taken) {
                        let sharing = users(j).iter().filter(|&&u| taken[u as usize]).count();
                        cost += 1.0 / sharing.max(1) as f32;
                    } else if taken[j as usize] && !widens(j, taken) {
                        // (Without this operation, its operand is to be widened for it.)
                        cost -= 1.0;
                    }
                });
                // (A select or a join is no arithmetic: it saves nothing by itself.)
                let saves = match self.insts[i as usize].op {
                    Op::Select(..) | Op::Phi(_) => 0.5,
                    _ => 1.0,
                };
                if cost > saves {
                    taken[i as usize] = false;
                    fewer = true;
                }
            }
            if fewer {
                continue;
            }
            // By group: the operations joined by their operands.
            let mut group: Vec<u32> = (0..taken.len() as u32).collect();
            fn root(group: &mut [u32], mut i: u32) -> u32 {
                while group[i as usize] != i {
                    group[i as usize] = group[group[i as usize] as usize];
                    i = group[i as usize];
                }
                i
            }
            for &(_, i) in code.iter().filter(|c| taken[c.1 as usize]) {
                for_each_operand(&self.insts[i as usize].op, |x| {
                    if let V::Inst(j) = x
                        && taken[j as usize]
                    {
                        let (a, b) = (root(&mut group, i), root(&mut group, j));
                        group[a as usize] = b;
                    }
                });
            }
            let mut sums: HashMap<u32, (u32, f32)> = HashMap::new();
            for &(_, i) in code.iter().filter(|c| taken[c.1 as usize]) {
                let mut cost = f32::from(u8::from(widens(i, taken)));
                for_each_operand(&self.insts[i as usize].op, |x| {
                    if self.is_f32(x) && narrows(x, taken) {
                        let V::Inst(j) = x else { return };
                        let sharing = users(j).iter().filter(|&&u| taken[u as usize]).count();
                        cost += 1.0 / sharing.max(1) as f32;
                    }
                });
                let sum = sums.entry(root(&mut group, i)).or_default();
                sum.0 += u32::from(!matches!(
                    self.insts[i as usize].op,
                    Op::Select(..) | Op::Phi(_)
                ));
                sum.1 += cost;
            }
            for &(_, i) in code {
                if taken[i as usize] {
                    let (saves, cost) = sums[&root(&mut group, i)];
                    if cost * 2.0 > saves as f32 {
                        taken[i as usize] = false;
                        fewer = true;
                    }
                }
            }
            if !fewer {
                return;
            }
        }
    }

    /// Writes the instructions `taken` in 16 bits, with the conversions they need: how many.
    fn rewrite_halves(&mut self, code: &[(usize, u32)], taken: &[bool]) -> u32 {
        let half = self.ty(TypeDef::Half);
        let (i16t, i32t, f32t) = (self.int(16), self.int(32), self.float());
        // After which instruction, and what: (the narrowed value of each, the widened).
        let mut after: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut narrow: HashMap<u32, V> = HashMap::new();
        let mut wide: HashMap<u32, V> = HashMap::new();
        let mut conversions = 0;
        let mut make = |m: &mut Module, at: u32, ty, op: Op| {
            let n = m.insts.len() as u32;
            m.insts.push(super::super::Inst { ty, op });
            after.entry(at).or_default().push(n);
            V::Inst(n)
        };
        for &(_, i) in code {
            let mut op = self.insts[i as usize].op.clone();
            if taken[i as usize] {
                let mut wanted = Vec::new();
                for_each_operand(&op, |x| {
                    if self.is_f32(x) {
                        wanted.push(x);
                    }
                });
                for x in wanted {
                    let V::Inst(j) = x else { continue };
                    if taken[j as usize] || narrow.contains_key(&j) {
                        continue;
                    }
                    let to = match self.widened(x) {
                        Some(bits) => {
                            let low = make(self, j, i16t, Op::Cast(Cast::Trunc, bits));
                            make(self, j, half, Op::Cast(Cast::Bitcast, low))
                        }
                        None => {
                            conversions += 1;
                            make(self, j, half, Op::Cast(Cast::FpTrunc, x))
                        }
                    };
                    narrow.insert(j, to);
                }
            } else if let Op::Call(f, args) = &op
                && self.funcs[*f as usize].name == "dx.op.legacyF32ToF16"
                && let Some(&V::Inst(j)) = args.get(1)
                && taken[j as usize]
            {
                let bits = make(self, j, i16t, Op::Cast(Cast::Bitcast, V::Inst(j)));
                self.insts[i as usize].op = Op::Cast(Cast::ZExt, bits);
                debug_assert_eq!(self.insts[i as usize].ty, i32t);
            } else {
                let mut wanted = Vec::new();
                for_each_operand(&op, |x| {
                    if let V::Inst(j) = x
                        && taken[j as usize]
                    {
                        wanted.push(j);
                    }
                });
                for &j in &wanted {
                    if let std::collections::hash_map::Entry::Vacant(e) = wide.entry(j) {
                        conversions += 1;
                        e.insert(make(self, j, f32t, Op::Cast(Cast::FpExt, V::Inst(j))));
                    }
                }
                if !wanted.is_empty() {
                    map_operands(&mut op, |x| {
                        if let V::Inst(j) = *x
                            && let Some(&w) = wide.get(&j)
                        {
                            *x = w;
                        }
                    });
                    self.insts[i as usize].op = op;
                }
            }
        }
        for &(_, i) in code {
            if !taken[i as usize] {
                continue;
            }
            let mut op = self.insts[i as usize].op.clone();
            if let Op::Call(f, args) = &mut op {
                let (name, attr) = {
                    let f = &self.funcs[*f as usize];
                    (f.name.replace(".f32", ".f16"), f.attr)
                };
                let params = std::iter::once(i32t)
                    .chain(std::iter::repeat_n(half, args.len() - 1))
                    .collect();
                let ty = self.func_ty(half, params);
                self.ptr(ty);
                let V::Func(n) = self.function(&name, ty, attr.or(Some(Attr::ReadNone)), false)
                else {
                    unreachable!()
                };
                *f = n;
            }
            let mut consts = Vec::new();
            for_each_operand(&op, |x| {
                if let Some(k) = self.f32_value(x)
                    && self.is_f32(x)
                {
                    consts.push((x, k));
                }
            });
            for (x, k) in consts {
                let to = self.constant(half, super::super::Const::Float(half_bits(k)));
                map_operands(&mut op, |y| {
                    if *y == x {
                        *y = to;
                    }
                });
            }
            map_operands(&mut op, |x| {
                if let V::Inst(j) = *x
                    && !taken[j as usize]
                    && let Some(&n) = narrow.get(&j)
                {
                    *x = n;
                }
            });
            self.insts[i as usize].op = op;
            self.insts[i as usize].ty = half;
        }
        for blk in &mut self.blocks {
            let mut body = Vec::with_capacity(blk.body.len());
            for p in &blk.phis {
                body.extend(after.get(p).into_iter().flatten());
            }
            for &i in &blk.body {
                body.push(i);
                body.extend(after.get(&i).into_iter().flatten());
            }
            blk.body = body;
        }
        conversions
    }

    /// Whether the module computes in halves.
    pub(crate) fn has_halves(&self) -> bool {
        self.type_ids.contains_key(&TypeDef::Half)
    }
}

/// The half nearest `x`, a zero or a number of a normal half's range, ties to even.
fn half_bits(x: f32) -> u32 {
    let (sign, a) = (x.to_bits() >> 16 & 0x8000, x.to_bits() & 0x7FFF_FFFF);
    if a == 0 {
        return sign;
    }
    let rebased = a - 0x3800_0000;
    sign | (rebased + 0xFFF + (rebased >> 13 & 1)) >> 13
}

#[cfg(test)]
mod tests {
    use super::super::super::{Term, Ty};
    use super::*;

    fn call(m: &mut Module, suffix: &str, ret: Ty, opcode: u32, args: &[V], effect: bool) -> V {
        let mut params = vec![m.int(32)];
        params.extend(args.iter().map(|&a| m.type_of(a)));
        let ty = m.func_ty(ret, params);
        m.ptr(ty);
        let attr = if effect {
            Attr::NoUnwind
        } else {
            Attr::ReadNone
        };
        let f = m.function(&format!("dx.op.{suffix}"), ty, Some(attr), false);
        let mut all = vec![m.i32(opcode)];
        all.extend_from_slice(args);
        m.call(0, f, all)
    }

    /// A program of two inputs, clamped, that writes `make`'s value as a colour, or samples there.
    fn program(place: bool, make: impl Fn(&mut Module, V, V) -> V) -> Module {
        let mut m = Module::default();
        let (f32t, void) = (m.float(), m.void());
        let fty = m.func_ty(void, vec![]);
        m.ptr(fty);
        m.function("main", fty, None, true);
        let b = m.new_block();
        let input = m.global("in", f32t, 3);
        let x = m.load(b, input);
        let y = call(&mut m, "loadInput.f32", f32t, 4, &[], false);
        let [x, y] = [x, y].map(|v| call(&mut m, "unary.f32", f32t, 7, &[v], false));
        let v = make(&mut m, x, y);
        if place {
            call(&mut m, "sample.f32", void, 60, &[v], true);
        } else {
            call(&mut m, "storeOutput.f32", void, 5, &[v], true);
        }
        m.terminate(b, Term::Ret);
        m
    }

    /// Eight products and sums of two numbers of [0, 1].
    fn shade(m: &mut Module, x: V, y: V) -> V {
        let one = m.f32(1f32.to_bits());
        let mut v = m.bin(0, Bin::Mul, x, y);
        for _ in 0..3 {
            let w = m.bin(0, Bin::Sub, one, v);
            v = m.bin(0, Bin::Mul, w, x);
        }
        m.bin(0, Bin::Add, v, y)
    }

    fn halves(m: &Module) -> usize {
        let half = |i: &&u32| matches!(m.types[m.insts[**i as usize].ty.0 as usize], TypeDef::Half);
        m.blocks[0].body.iter().filter(half).count()
    }

    #[test]
    fn a_colour_with_a_bound_is_computed_in_halves() {
        let mut m = program(false, shade);
        let did = m.halve(false);
        // (The eight, and the two clamps: their operands have no bound.)
        assert_eq!((did.floats, did.unbound, did.done), (10, 2, 8));
        // Two clamped inputs narrowed, the colour widened.
        assert_eq!(did.conversions, 3);
        assert_eq!(halves(&m), 10);
        assert!(m.has_halves());
        m.write();
    }

    #[test]
    fn a_place_stays_in_32_bits() {
        let mut m = program(true, shade);
        let did = m.halve(true);
        assert_eq!((did.floats, did.full, did.done), (10, 10, 0));
        assert!(!m.has_halves());
    }

    #[test]
    fn what_has_no_bound_is_taken_only_boldly() {
        let brighter = |m: &mut Module, x: V, y: V| {
            let input = V::Global(0);
            let light = m.load(0, input);
            let lit = m.bin(0, Bin::Mul, light, x);
            let lit = m.bin(0, Bin::Mul, lit, y);
            let lit = m.bin(0, Bin::Add, lit, x);
            let lit = m.bin(0, Bin::Mul, lit, y);
            let lit = m.bin(0, Bin::Add, lit, x);
            let lit = m.bin(0, Bin::Mul, lit, y);
            m.bin(0, Bin::Mul, lit, x)
        };
        assert_eq!(program(false, brighter).halve(false).done, 0);
        assert!(program(false, brighter).halve(true).done >= 7);
    }

    #[test]
    fn an_operation_that_costs_what_it_saves_is_left() {
        let mut m = program(false, |m, x, y| m.bin(0, Bin::Mul, x, y));
        assert_eq!(m.halve(false).done, 0);
        assert!(!m.has_halves());
    }

    #[test]
    fn constants_are_the_nearest_half() {
        for (x, h) in [
            (1.0, 0x3C00),
            (-2.0, 0xC000),
            (0.0, 0),
            (0.1, 0x2E66),
            (LEAST, 0x0400),
            (1.0 + 1.0 / 2048.0, 0x3C00),
            (1.0 + 3.0 / 2048.0, 0x3C02),
        ] {
            assert_eq!(half_bits(x), h, "{x}");
        }
    }
}
