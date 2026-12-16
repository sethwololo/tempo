//! The passes against an interpreter, on random programs: whatever passes
//! run, a program stores what it stored. From vodka
//! `crates/larp-shader/src/emit/bitcode/opt.rs` (its tests `run`, `Gen`,
//! `random_program`, `every_pass_leaves_what_random_programs_store`; larp's
//! before it).

use super::tests::{Kit, kit};
use super::*;

/// Runs `m` on `inputs`: the stores it makes, in order (and how it
/// ended). Reads a value before its definition ran: a panic.
pub(super) fn run(m: &Module, inputs: &[u32]) -> Vec<(String, Vec<u64>)> {
    let mut vals: Vec<Option<u64>> = vec![None; m.insts.len()];
    let mut memory = [0u64; 16];
    let mut trace = Vec::new();
    let eval = |vals: &[Option<u64>], v: V| -> u64 {
        match v {
            V::Inst(i) => vals[i as usize].expect("a value defined before its use"),
            V::Const(c) => match (&m.consts[c as usize].1, m.int_bits(m.consts[c as usize].0)) {
                (Const::Int(x), Some(bits)) => *x as u64 & mask(bits),
                (Const::Float(bits), _) => u64::from(*bits),
                _ => 0,
            },
            _ => panic!("a global or function as a value"),
        }
    };
    let (mut b, mut from) = (0usize, usize::MAX);
    for _ in 0..4000 {
        let blk = &m.blocks[b];
        // Joins take their values together, before any is assigned.
        let joined: Vec<(u32, u64)> = blk
            .phis
            .iter()
            .map(|&p| {
                let Op::Phi(incoming) = &m.insts[p as usize].op else {
                    panic!("a join")
                };
                let v = incoming
                    .iter()
                    .find(|x| x.1 == from)
                    .expect("a value for the edge taken");
                (p, eval(&vals, v.0))
            })
            .collect();
        for (p, x) in joined {
            vals[p as usize] = Some(x);
        }
        for &i in &blk.body {
            let inst = &m.insts[i as usize];
            let bits = m.int_bits(inst.ty);
            let float = |x: u64| f32::from_bits(x as u32);
            let r = match &inst.op {
                Op::Bin(op, x, y) => {
                    let (x, y) = (eval(&vals, *x), eval(&vals, *y));
                    match bits {
                        Some(bits) => {
                            let r = match op {
                                Bin::Add => x.wrapping_add(y),
                                Bin::Sub => x.wrapping_sub(y),
                                Bin::Mul => x.wrapping_mul(y),
                                Bin::And => x & y,
                                Bin::Or => x | y,
                                Bin::Xor => x ^ y,
                                Bin::Shl => x << y,
                                Bin::LShr => x >> y,
                                Bin::AShr => (signed(bits, x) >> y) as u64,
                                _ => panic!("no divisions here"),
                            };
                            r & mask(bits)
                        }
                        None => {
                            let (x, y) = (float(x), float(y));
                            let r = match op {
                                Bin::Add => x + y,
                                Bin::Sub => x - y,
                                _ => x * y,
                            };
                            u64::from(r.to_bits())
                        }
                    }
                }
                Op::Cmp(p, x, y) => {
                    let wide = m.int_bits(m.type_of(*x));
                    let (x, y) = (eval(&vals, *x), eval(&vals, *y));
                    let holds = match wide {
                        Some(bits) => {
                            let (sx, sy) = (signed(bits, x), signed(bits, y));
                            match *p {
                                pred::EQ => x == y,
                                pred::NE => x != y,
                                pred::IUGT => x > y,
                                pred::IUGE => x >= y,
                                pred::IULT => x < y,
                                pred::IULE => x <= y,
                                pred::SGT => sx > sy,
                                pred::SGE => sx >= sy,
                                pred::SLT => sx < sy,
                                _ => sx <= sy,
                            }
                        }
                        None => {
                            let (x, y) = (float(x), float(y));
                            if x.is_nan() || y.is_nan() {
                                p & 8 != 0
                            } else {
                                (p & 1 != 0 && x == y)
                                    || (p & 2 != 0 && x > y)
                                    || (p & 4 != 0 && x < y)
                            }
                        }
                    };
                    u64::from(holds)
                }
                Op::Select(c, t, f) => {
                    if eval(&vals, *c) != 0 {
                        eval(&vals, *t)
                    } else {
                        eval(&vals, *f)
                    }
                }
                Op::Cast(op, x) => {
                    let from_bits = m.int_bits(m.type_of(*x));
                    let x = eval(&vals, *x);
                    match (op, from_bits, bits) {
                        (Cast::Bitcast, _, _) => x,
                        (Cast::ZExt, _, _) => x,
                        (Cast::SExt, Some(f), Some(t)) => signed(f, x) as u64 & mask(t),
                        (Cast::Trunc, _, Some(t)) => x & mask(t),
                        _ => panic!("a cast the generator does not make"),
                    }
                }
                Op::Call(f, args) => {
                    let a: Vec<u64> = args.iter().map(|&v| eval(&vals, v)).collect();
                    let name = m.funcs[*f as usize].name.as_str();
                    match name {
                        "dx.op.loadInput.i32" => {
                            u64::from(inputs[(a[0] ^ a[1]) as usize % inputs.len()])
                        }
                        "dx.op.unaryBits.i32" if a[0] == 31 => {
                            u64::from((a[1] as u32).count_ones())
                        }
                        "dx.op.tertiary.i32" if matches!(a[0], 51 | 52) => {
                            let width = (a[1] as u32) & 31;
                            let offset = (a[2] as u32) & 31;
                            let val = a[3] as u32;
                            let res = if width == 0 {
                                0
                            } else if width + offset < 32 {
                                let shl = val << (32 - width - offset);
                                if a[0] == 51 {
                                    ((shl as i32) >> (32 - width)) as u32
                                } else {
                                    shl >> (32 - width)
                                }
                            } else if a[0] == 51 {
                                ((val as i32) >> offset) as u32
                            } else {
                                val >> offset
                            };
                            u64::from(res)
                        }
                        "dx.op.binary.i32" => a[0].min(a[1]),
                        "dx.op.cbufferLoadLegacy.i32" => u64::from(
                            inputs[a[0] as usize % inputs.len()].rotate_left(a[1] as u32 & 31),
                        ),
                        "dx.op.bufferLoad.i32" => memory[(a[0] ^ a[1]) as usize % 16],
                        "dx.op.waveReadLaneFirst.i32" => a[0] ^ a[1],
                        _ => {
                            memory[a[0] as usize % 16] = a[1];
                            trace.push((name.to_owned(), a));
                            0
                        }
                    }
                }
                _ => panic!("an instruction the generator does not make"),
            };
            vals[i as usize] = Some(r);
        }
        from = b;
        b = match blk.term.expect("a terminator") {
            Term::Ret => {
                trace.push(("ret".into(), Vec::new()));
                return trace;
            }
            Term::Br(t) => t,
            Term::CondBr(c, t, f) => {
                if eval(&vals, c) != 0 {
                    t
                } else {
                    f
                }
            }
        };
    }
    trace.push(("still running".into(), Vec::new()));
    trace
}

/// A random structured program over a few registers, as the lowering
/// makes them: every register joined at every join, conditions tested
/// again behind their branch, values computed again.
struct Gen {
    k: Kit,
    rng: u64,
    regs: Vec<V>,
    conds: Vec<V>,
    cur: usize,
    input: V,
    table: V,
    wave: V,
    /// The operands of the block's last read (to read the place again,
    /// and to store to it).
    last: Option<(V, V)>,
}

impl Gen {
    fn next(&mut self, n: u64) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 11) % n
    }

    fn reg(&mut self) -> V {
        let n = self.next(self.regs.len() as u64) as usize;
        self.regs[n]
    }

    /// A register or a small constant.
    fn value(&mut self) -> V {
        match self.next(4) {
            0 => {
                let k = [0u32, 1, 2, 31, u32::MAX, 0x8000_0000, 7][self.next(7) as usize];
                self.k.m.i32(k)
            }
            _ => self.reg(),
        }
    }

    fn cond(&mut self) -> V {
        let c = self.cur;
        let made = match self.next(6) {
            0 if !self.conds.is_empty() => {
                let n = self.next(self.conds.len() as u64) as usize;
                return self.conds[n];
            }
            1 if self.conds.len() > 1 => {
                let (a, b) = (
                    self.next(self.conds.len() as u64),
                    self.next(self.conds.len() as u64),
                );
                let op = [Bin::And, Bin::Or, Bin::Xor][self.next(3) as usize];
                self.k
                    .m
                    .bin(c, op, self.conds[a as usize], self.conds[b as usize])
            }
            2 if !self.conds.is_empty() => {
                let n = self.next(self.conds.len() as u64) as usize;
                let t = self.k.m.bool(true);
                self.k.m.bin(c, Bin::Xor, self.conds[n], t)
            }
            _ => {
                let p = pred::EQ + self.next(10) as u8;
                let (x, y) = (self.reg(), self.value());
                self.k.m.cmp(c, p, x, y)
            }
        };
        self.conds.push(made);
        made
    }

    fn statement(&mut self) {
        let c = self.cur;
        let d = self.next(self.regs.len() as u64) as usize;
        let i32t = self.k.m.int(32);
        let f32t = self.k.m.float();
        let r = match self.next(14) {
            0..=3 => {
                let op = [Bin::Add, Bin::Sub, Bin::Mul, Bin::And, Bin::Or, Bin::Xor]
                    [self.next(6) as usize];
                let (x, y) = (self.value(), self.value());
                self.k.m.bin(c, op, x, y)
            }
            4 => {
                let op = [Bin::Shl, Bin::LShr, Bin::AShr][self.next(3) as usize];
                let x = self.value();
                let by = self.next(32) as u32;
                let by = self.k.m.i32(by);
                self.k.m.bin(c, op, x, by)
            }
            5 | 6 => {
                // A guarded write: the old value where the guard fails.
                let g = self.cond();
                let x = self.value();
                self.k.m.select(self.cur, g, x, self.regs[d])
            }
            7 => {
                let (x, y) = (self.value(), self.value());
                let f = [self.k.pure, self.input, self.table, self.wave][self.next(4) as usize];
                self.k.m.call(c, f, vec![x, y])
            }
            8 | 9 => {
                let again = self.next(2) == 0;
                let (x, y) = match self.last {
                    Some(last) if again => last,
                    _ => (self.value(), self.value()),
                };
                self.last = Some((x, y));
                self.k.m.call(c, self.k.reads, vec![x, y])
            }
            10 => {
                // A store, half the time to the place read last.
                let (mut x, y) = (self.value(), self.value());
                let there = self.next(2) == 0;
                if let Some((a, b)) = self.last
                    && there
                {
                    x = self.k.m.bin(c, Bin::Xor, a, b);
                }
                self.k.m.call(c, self.k.writes, vec![x, y]);
                return;
            }
            11 => {
                // Float arithmetic, read back as bits.
                let (x, y) = (self.value(), self.value());
                let (x, y) = (
                    self.k.m.cast(c, Cast::Bitcast, x, f32t),
                    self.k.m.cast(c, Cast::Bitcast, y, f32t),
                );
                let op = [Bin::Add, Bin::Sub, Bin::Mul][self.next(3) as usize];
                let f = self.k.m.bin(c, op, x, y);
                if self.next(2) == 0 {
                    let p = self.next(16) as u8;
                    let t = self.k.m.cmp(c, p, f, y);
                    self.conds.push(t);
                }
                self.k.m.cast(c, Cast::Bitcast, f, i32t)
            }
            12 => {
                let g = self.cond();
                self.k.m.cast(self.cur, Cast::ZExt, g, i32t)
            }
            _ => {
                let x = self.value();
                let f = self.k.m.cast(c, Cast::Bitcast, x, f32t);
                self.k.m.cast(c, Cast::Bitcast, f, i32t)
            }
        };
        self.regs[d] = r;
    }

    fn code(&mut self, depth: u32) {
        for _ in 0..1 + self.next(6) {
            match self.next(8) {
                0 | 1 if depth > 0 => self.branch(depth - 1),
                2 if depth > 0 => self.repeat(depth - 1),
                _ => self.statement(),
            }
        }
    }

    /// if / else, every register joined.
    fn branch(&mut self, depth: u32) {
        let c = self.cond();
        let i32t = self.k.m.int(32);
        let (then, other, join) = (
            self.k.m.new_block(),
            self.k.m.new_block(),
            self.k.m.new_block(),
        );
        self.k.m.terminate(self.cur, Term::CondBr(c, then, other));
        let (before, known) = (self.regs.clone(), self.conds.len());
        self.cur = then;
        self.last = None;
        self.code(depth);
        let (then_regs, then_end) = (std::mem::replace(&mut self.regs, before), self.cur);
        self.k.m.terminate(then_end, Term::Br(join));
        self.conds.truncate(known);
        self.cur = other;
        self.last = None;
        if self.next(3) != 0 {
            self.code(depth);
        }
        let other_end = self.cur;
        self.k.m.terminate(other_end, Term::Br(join));
        self.conds.truncate(known);
        for (r, &t) in then_regs.iter().enumerate() {
            let p = self.k.m.phi(join, i32t);
            self.k
                .m
                .set_phi(p, vec![(t, then_end), (self.regs[r], other_end)]);
            self.regs[r] = p;
        }
        self.cur = join;
        self.last = None;
    }

    /// A loop that runs at most a few times, every register joined at
    /// its head.
    fn repeat(&mut self, depth: u32) {
        let i32t = self.k.m.int(32);
        let (head, exit) = (self.k.m.new_block(), self.k.m.new_block());
        let before = self.cur;
        self.k.m.terminate(before, Term::Br(head));
        let entering = self.regs.clone();
        let joins: Vec<V> = (0..self.regs.len())
            .map(|_| self.k.m.phi(head, i32t))
            .collect();
        let count = self.k.m.phi(head, i32t);
        self.regs = joins.clone();
        let known = self.conds.len();
        self.cur = head;
        self.last = None;
        self.code(depth);
        let one = self.k.m.i32(1);
        let next = self.k.m.bin(self.cur, Bin::Add, count, one);
        let limit = 1 + self.next(3) as u32;
        let limit = self.k.m.i32(limit);
        let mut more = self.k.m.cmp(self.cur, pred::IULT, next, limit);
        if self.next(2) == 0 {
            let c = self.cond();
            more = self.k.m.bin(self.cur, Bin::And, more, c);
        }
        let latch = self.cur;
        self.k.m.terminate(latch, Term::CondBr(more, head, exit));
        for (r, &p) in joins.iter().enumerate() {
            self.k
                .m
                .set_phi(p, vec![(entering[r], before), (self.regs[r], latch)]);
        }
        let zero = self.k.m.i32(0);
        self.k.m.set_phi(count, vec![(zero, before), (next, latch)]);
        self.conds.truncate(known);
        self.cur = exit;
        self.last = None;
    }
}

fn random_program(seed: u64) -> Module {
    let mut k = kit();
    let i32t = k.m.int(32);
    let fty = k.m.func_ty(i32t, vec![i32t, i32t]);
    let input =
        k.m.function("dx.op.loadInput.i32", fty, Some(Attr::ReadNone), false);
    let table = k.m.function(
        "dx.op.cbufferLoadLegacy.i32",
        fty,
        Some(Attr::ReadOnly),
        false,
    );
    let wave = k.m.function(
        "dx.op.waveReadLaneFirst.i32",
        fty,
        Some(Attr::NoUnwind),
        false,
    );
    let b = k.b;
    let mut g = Gen {
        k,
        rng: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
        regs: Vec::new(),
        conds: Vec::new(),
        cur: b,
        input,
        table,
        wave,
        last: None,
    };
    for r in 0..5 {
        let (x, y) = (g.k.m.i32(r), g.k.m.i32(r * 3));
        let v = g.k.m.call(b, input, vec![x, y]);
        g.regs.push(v);
    }
    g.code(3);
    g.code(2);
    // Every register is read at the end.
    for r in 0..g.regs.len() {
        let at = g.k.m.i32(r as u32);
        g.k.m.call(g.cur, g.k.writes, vec![at, g.regs[r]]);
    }
    g.k.m.terminate(g.cur, Term::Ret);
    g.k.m
}

#[test]
fn every_pass_leaves_what_random_programs_store() {
    let mut removed = 0;
    for seed in 1..=400u64 {
        let plain = random_program(seed);
        let inputs: Vec<Vec<u32>> = (0..6u32)
            .map(|n| {
                (0..7u32)
                    .map(|i| match n {
                        0 => 0,
                        1 => i,
                        2 => u32::MAX - i,
                        _ => {
                            (seed as u32 ^ n)
                                .wrapping_mul(0x9E37_79B9)
                                .rotate_left(i * 5)
                                ^ (i << 28)
                        }
                    })
                    .collect()
            })
            .collect();
        let expected: Vec<_> = inputs.iter().map(|i| run(&plain, i)).collect();
        let written: usize = plain
            .blocks
            .iter()
            .map(|b| b.body.len() + b.phis.len())
            .sum();
        for passes in [
            DEAD,
            FOLD,
            REUSE,
            FACTS,
            LOADS,
            FIXED,
            INT_RANGE,
            HOIST,
            DOM_LOADS,
            WIDE,
            FOLD | FACTS,
            FOLD | REUSE | DEAD,
            REUSE | DEAD | REGISTERS,
            IDIOMS,
            IDIOMS | DEAD,
            GUARDS | DEAD,
            GUARDS | FOLD,
            GUARDS | FOLD | DEAD,
            GUARDS | FOLD | DEAD | FIXED | REUSE,
            WAVES | FOLD,
            WAVES | DEAD,
            FOLD | REUSE | DEAD | GUARDS | IDIOMS | WAVES,
            ALL & !(GUARDS | IDIOMS | WAVES),
            ALL & !PROFILES,
            ALL,
        ] {
            let mut m = random_program(seed);
            m.optimise(passes);
            for (i, want) in inputs.iter().zip(&expected) {
                assert_eq!(&run(&m, i), want, "seed {seed}, passes {passes}");
            }
            if passes == ALL {
                let left: usize = m.blocks.iter().map(|b| b.body.len() + b.phis.len()).sum();
                removed += written - left;
            }
            m.write();
        }
    }
    // The programs are of the wasteful kind: the passes find work.
    assert!(removed > 4000, "{removed} instructions removed");
}

/// Every profile, as a pixel program and as another, with the pressure
/// passes working on programs this small.
#[test]
fn every_profile_leaves_what_random_programs_store() {
    use crate::emit::by_hash::OptProfile::*;
    pressure::TEST_THRESHOLDS.set([2, 3]);
    let mut moved = 0;
    for seed in 1..=200u64 {
        let plain = random_program(seed);
        let inputs: Vec<Vec<u32>> = (0..4u32)
            .map(|n| {
                (0..7u32)
                    .map(|i| match n {
                        0 => 0,
                        1 => i,
                        _ => {
                            (seed as u32 ^ n)
                                .wrapping_mul(0x9E37_79B9)
                                .rotate_left(i * 5)
                                ^ (i << 28)
                        }
                    })
                    .collect()
            })
            .collect();
        let expected: Vec<_> = inputs.iter().map(|i| run(&plain, i)).collect();
        for profile in [
            Auto,
            Standard,
            Balanced,
            Aggressive,
            NoFixed,
            NoHoist,
            RematOnly,
            BalancedRemat,
            BalancedSinkRemat,
            AggressiveRemat,
            AggressiveSinkRemat,
            NoHoistRemat,
            NoFixedRemat,
            WideLoads,
            BalancedWide,
            BalancedRematWide,
            BalancedSinkRematWide,
            NoHoistWide,
            AggressiveSinkRematWide,
            LoopOnlyDesc,
            LoopOnlyDescWide,
        ] {
            for pixel in [false, true] {
                let mut m = random_program(seed);
                let mut without = random_program(seed);
                if pixel {
                    m.set_pixel_stage();
                    without.set_pixel_stage();
                }
                without.optimise_with_profile(ALL & !REGISTERS, profile);
                m.optimise_with_profile(ALL, profile);
                for (i, want) in inputs.iter().zip(&expected) {
                    assert_eq!(&run(&m, i), want, "seed {seed}, {profile:?}, pixel {pixel}");
                }
                let order = |m: &Module| -> Vec<Vec<u32>> {
                    m.blocks.iter().map(|b| b.body.clone()).collect()
                };
                moved += usize::from(order(&m) != order(&without));
                m.write();
            }
        }
    }
    pressure::TEST_THRESHOLDS.set([48, 64]);
    // The pressure passes find work in them.
    assert!(
        moved > 1000,
        "{moved} programs changed by the pressure passes"
    );
}
