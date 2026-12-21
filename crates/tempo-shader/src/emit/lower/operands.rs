//! Operands, and the float helpers of the vector ALU.

use super::*;

impl<'a> Lower<'a> {
    // ---- operands ----

    pub(super) fn operand(&mut self, inst: &Inst, op: &Operand) -> Result<V, Why> {
        match *op {
            Operand::Scalar { code: NULL, .. } => Ok(self.s.m.i32(0)),
            Operand::Scalar { code, .. } => {
                let v = inst.read(Reg::S(code)).ok_or("an unread operand")?;
                self.i32_of(v)
            }
            Operand::Vector { reg, .. } => {
                let v = inst.read(Reg::V(reg)).ok_or("an unread operand")?;
                self.i32_of(v)
            }
            Operand::Const(c) => crate::resource::inline(c)
                .map(|x| self.s.m.i32(x))
                .ok_or("a special operand (vccz, execz, scc, lds_direct)"),
            Operand::Literal(x) => Ok(self.s.m.i32(x)),
            Operand::Attr { .. } => Err("an attribute operand"),
        }
    }

    /// An operand read as f16 data: GFX10 puts an inline f16 constant in
    /// the low half of the operand (upstream PR #637, checked there against
    /// the instruction encodings; the half-and-half reading taken from PR
    /// #458 gave the high half the constant too).
    pub(super) fn f16_operand(&mut self, inst: &Inst, op: &Operand) -> Result<V, Why> {
        match *op {
            Operand::Const(c @ 240..=248) => Ok(self.s.m.i32(inline_f16(c))),
            _ => self.operand(inst, op),
        }
    }

    pub(super) fn as_float(&mut self, x: V) -> V {
        self.s.m.cast(self.cur, Cast::Bitcast, x, self.s.t.f32)
    }

    pub(super) fn as_int(&mut self, f: V) -> V {
        self.s.m.cast(self.cur, Cast::Bitcast, f, self.s.t.i32)
    }

    /// The SDWA operand selection of source `k`: a byte or word of the
    /// dword, zero- or sign-extended (none: the whole dword).
    pub(super) fn sdwa_src(inst: &Inst, k: usize) -> Option<(u8, bool)> {
        let Fields::Valu(v) = &inst.fields else {
            return None;
        };
        let s = v.sdwa?;
        let sel = *s.src_sel.get(k)?;
        let sext = s.sext >> k & 1 != 0;
        (sel < 6).then_some((sel, sext))
    }

    /// Bits `sel` (0-3 a byte, 4-5 a word) of `x`, extended.
    pub(super) fn select_bits(&mut self, x: V, sel: u8, sext: bool) -> V {
        let c = self.cur;
        let (width, at) = if sel < 4 {
            (8, 8 * sel)
        } else {
            (16, 16 * (sel - 4))
        };
        let left = self.s.m.i32(u32::from(32 - width - at));
        let t = self.s.m.bin(c, Bin::Shl, x, left);
        let right = self.s.m.i32(32 - u32::from(width));
        let op = if sext { Bin::AShr } else { Bin::LShr };
        self.s.m.bin(c, op, t, right)
    }

    /// A float source with its abs/neg modifiers.
    pub(super) fn fsrc(&mut self, inst: &Inst, k: usize) -> Result<V, Why> {
        let Fields::Valu(v) = &inst.fields else {
            unreachable!()
        };
        let mut f = self.unmodified_fsrc(inst, k)?;
        if v.abs >> k & 1 != 0 {
            f = self.unary(6, f);
        }
        if v.neg >> k & 1 != 0 {
            let z = self.s.m.f32(0x8000_0000);
            f = self.s.m.bin(self.cur, Bin::Sub, z, f);
        }
        Ok(f)
    }

    /// Source `k` of `inst` as a float, before its absolute value and
    /// negation modifiers.
    pub(super) fn unmodified_fsrc(&mut self, inst: &Inst, k: usize) -> Result<V, Why> {
        let Fields::Valu(v) = &inst.fields else {
            unreachable!()
        };
        let op = *v.src.get(k).ok_or("a missing operand")?;
        let selected = Self::sdwa_src(inst, k);
        Ok(match op {
            _ if selected.is_some() => {
                let (sel, sext) = selected.expect("checked");
                let x = self.operand(inst, &op)?;
                let x = self.select_bits(x, sel, sext);
                self.as_float(x)
            }
            _ if k == 0 && self.src0.is_some() => {
                let x = self.src0.expect("checked");
                self.as_float(x)
            }
            Operand::Vector { reg, .. } | Operand::Scalar { code: reg, .. }
                if !matches!(op, Operand::Scalar { code: NULL, .. }) =>
            {
                let r = if matches!(op, Operand::Vector { .. }) {
                    Reg::V(reg)
                } else {
                    Reg::S(reg)
                };
                let val = inst.read(r).ok_or("an unread operand")?;
                match self.floats.get(&val) {
                    Some(&f) => f,
                    None => {
                        let x = self.i32_of(val)?;
                        self.as_float(x)
                    }
                }
            }
            _ => {
                let x = self.operand(inst, &op)?;
                self.as_float(x)
            }
        })
    }

    /// Whether [`Self::fsrc`] reads sources `j` and `k` of `inst` as one value: the
    /// same operand with the same selection and modifiers, neither replaced by
    /// another lane's value ([`Self::src0`]).
    pub(super) fn same_fsrc(&self, inst: &Inst, j: usize, k: usize) -> bool {
        let Fields::Valu(v) = &inst.fields else {
            return false;
        };
        let replaced = |i: usize| i == 0 && self.src0.is_some();
        let modifiers = |i: usize| (v.abs >> i & 1, v.neg >> i & 1);
        v.src.get(j).is_some()
            && v.src.get(j) == v.src.get(k)
            && !replaced(j)
            && !replaced(k)
            && Self::sdwa_src(inst, j) == Self::sdwa_src(inst, k)
            && modifiers(j) == modifiers(k)
    }

    pub(super) fn src(&mut self, inst: &Inst, k: usize) -> Result<V, Why> {
        let Fields::Valu(v) = &inst.fields else {
            unreachable!()
        };
        let op = *v.src.get(k).ok_or("a missing operand")?;
        if v.abs >> k & 1 != 0 || v.neg >> k & 1 != 0 {
            return Err("integer operand modifiers");
        }
        match self.src0 {
            Some(x) if k == 0 => Ok(x),
            _ => {
                let x = self.operand(inst, &op)?;
                Ok(match Self::sdwa_src(inst, k) {
                    Some((sel, sext)) => self.select_bits(x, sel, sext),
                    None => x,
                })
            }
        }
    }

    pub(super) fn unary(&mut self, op: u32, f: V) -> V {
        self.s.op(
            self.cur,
            "unary.f32",
            Attr::ReadNone,
            self.s.t.f32,
            op,
            &[f],
        )
    }

    pub(super) fn binary(&mut self, op: u32, a: V, b: V) -> V {
        self.s.op(
            self.cur,
            "binary.f32",
            Attr::ReadNone,
            self.s.t.f32,
            op,
            &[a, b],
        )
    }

    /// Whether fast float math is on (`bitcode::opt::FAST`): the lowering's
    /// part of it is the shorter forms of [`Self::max_min`],
    /// [`Self::f16_bits`], [`Self::med3`] and [`Self::trig_turns`]. From
    /// vodka v0.7.6 `crates/larp-shader/src/emit/lower.rs` (those functions
    /// under its `FAST_FP`).
    pub(super) fn fast_fp(&self) -> bool {
        super::super::shader_opt() & super::super::bitcode::opt::FAST != 0
    }

    /// The hardware's maximum (`max`) or minimum of two floats: as DXIL's
    /// FMax/FMin, but -0 orders below +0 (RDNA2 ISA, `v_max_f32`), where
    /// the compare and select DXIL specifies gives either zero.
    ///
    /// With fast float math the host's maximum or minimum alone, whichever
    /// zero it gives ([`Self::fast_fp`]).
    pub(super) fn max_min(&mut self, max: bool, a: V, b: V) -> V {
        let c = self.cur;
        let r = self.binary(if max { 35 } else { 36 }, a, b);
        if self.fast_fp() || levers::minmax_skips(&self.s.m, a, b) {
            return r;
        }
        let (ia, ib) = (self.as_int(a), self.as_int(b));
        let either = self.s.m.bin(c, Bin::Or, ia, ib);
        let magnitude = self.s.m.i32(0x7FFF_FFFF);
        let either = self.s.m.bin(c, Bin::And, either, magnitude);
        let zero = self.s.m.i32(0);
        let zeros = self.s.m.cmp(c, pred::EQ, either, zero);
        // Of two zeros, +0 unless both are -0 (max), -0 unless neither (min).
        let op = if max { Bin::And } else { Bin::Or };
        let sign = self.s.m.bin(c, op, ia, ib);
        let signed = self.as_float(sign);
        self.s.m.select(c, zeros, signed, r)
    }

    pub(super) fn fmad(&mut self, a: V, b: V, c: V) -> V {
        self.s.op(
            self.cur,
            "tertiary.f32",
            Attr::ReadNone,
            self.s.t.f32,
            46,
            &[a, b, c],
        )
    }

    /// Whether a rounding to a whole number ([`RCP_QUANTIZERS`]) reads the reciprocal `inst`
    /// writes after at most [`RCP_QUANT_DEPTH`] float multiplies or adds ([`RCP_CARRIERS`]);
    /// moves, selects and phis count none. Only there is a quotient one ULP off a whole step
    /// off (the title's `ceil(w * rcp(w / 2))`); elsewhere it stays one ULP, which is not worth
    /// [`Self::rcp_rounded`]'s cost in every shader.
    // shortcut: not followed, so left one ULP off where the host is: float compares
    // (`x * rcp(y) >= k` steps as `ceil` does), two carriers or more before the rounding, a
    // clamp (`v_med3_f32`) before it, the reciprocal as `v_mac`/`v_fmac`'s accumulator, and a
    // select with a modifier on either input.
    pub(super) fn rcp_quantized(&self, inst: &Inst) -> bool {
        let p = self.x.p;
        let r = &self.readers;
        let mut best: HashMap<Value, u32> = HashMap::new();
        let mut work: Vec<(Value, u32)> = inst
            .writes
            .iter()
            .filter(|w| matches!(w.0, Reg::V(_)))
            .map(|w| (w.1, 0))
            .collect();
        while let Some((val, depth)) = work.pop() {
            if best.get(&val).is_some_and(|&d| d <= depth) {
                continue;
            }
            best.insert(val, depth);
            for &phi in r.phis.get(&val).into_iter().flatten() {
                work.push((phi, depth));
            }
            for &(b, i) in r.insts.get(&val).into_iter().flatten() {
                let u = &p.blocks[b].insts[i];
                let operands = crate::ir::operand_reads(p, u);
                let regs: Vec<Reg> = u
                    .reads
                    .iter()
                    .filter(|rd| rd.1 == val && operands.contains(&rd.0))
                    .map(|rd| rd.0)
                    .collect();
                if regs.is_empty() {
                    continue;
                }
                if RCP_QUANTIZERS.contains(&u.name()) {
                    return true;
                }
                let next = if is_type_neutral_passthrough(u, &regs) {
                    depth
                } else if RCP_CARRIERS.contains(&u.name()) && depth < RCP_QUANT_DEPTH {
                    depth + 1
                } else {
                    continue;
                };
                for &(wr, w) in &u.writes {
                    if matches!(wr, Reg::V(_) | Reg::S(_)) {
                        work.push((w, next));
                    }
                }
            }
        }
        false
    }

    /// Multiply two half inputs and add a third without losing the side of a half
    /// rounding boundary. The product is exact in f32 (at most 22 significant
    /// bits). TwoSum recovers the signed error of adding the two f32 terms.
    pub(super) fn fused_half_sum(&mut self, a: V, b: V, addend: V) -> V {
        let c = self.cur;
        let product = self.s.m.bin(c, Bin::Mul, a, b);
        let sum = self.fmad(a, b, addend);
        let addend_part = self.s.m.bin(c, Bin::Sub, sum, product);
        let product_part = self.s.m.bin(c, Bin::Sub, sum, addend_part);
        let product_error = self.s.m.bin(c, Bin::Sub, product, product_part);
        let addend_error = self.s.m.bin(c, Bin::Sub, addend, addend_part);
        let error = self.s.m.bin(c, Bin::Add, product_error, addend_error);
        self.rounded_to_odd(sum, error)
    }

    /// `sum` rounded to odd before a narrowing: where `error` (the exact value less `sum`)
    /// is not zero, its low bit set on the side toward the exact value; an already odd sum
    /// stays put. The narrowing then rounds as if from the exact value.
    pub(super) fn rounded_to_odd(&mut self, sum: V, error: V) -> V {
        let c = self.cur;
        let bits = self.as_int(sum);
        let error_bits = self.as_int(error);
        let signs = self.s.m.bin(c, Bin::Xor, bits, error_bits);
        let shift = self.s.m.i32(31);
        let down = self.s.m.bin(c, Bin::AShr, signs, shift);
        let towards = self.s.m.bin(c, Bin::Add, bits, down);
        let one = self.s.m.i32(1);
        let odd = self.s.m.bin(c, Bin::Or, towards, one);
        let magnitude = self.unary(6, error);
        let zero = self.s.m.f32(0);
        // Ordered comparison also preserves the original result for infinities and NaNs.
        let inexact = self.s.m.cmp(c, pred::OGT, magnitude, zero);
        let result = self.s.m.select(c, inexact, odd, bits);
        self.as_float(result)
    }

    /// What `a + b` leaves out of `sum`, their f32 sum (TwoSum): exact where neither
    /// overflows.
    pub(super) fn sum_error(&mut self, a: V, b: V, sum: V) -> V {
        let c = self.cur;
        let b_part = self.s.m.bin(c, Bin::Sub, sum, a);
        let a_part = self.s.m.bin(c, Bin::Sub, sum, b_part);
        let a_error = self.s.m.bin(c, Bin::Sub, a, a_part);
        let b_error = self.s.m.bin(c, Bin::Sub, b, b_part);
        self.s.m.bin(c, Bin::Add, a_error, b_error)
    }

    /// `a * b + addend` in f32 for a narrowing to a half, of f32 inputs: the host's
    /// multiply-add rounded to odd by the side the exact value is on, so the half is
    /// rounded once, as the console's `v_fma_mixlo_f16` and `v_fma_mixhi_f16` are
    /// (docs/notes/reference-cases-on-the-card.md). The side is that of the rounded
    /// product's error (a multiply-add less the product, exact where the host fuses it)
    /// plus the error of adding the addend to the product; where the host does not fuse,
    /// the second alone. Where halves round toward zero ([`Self::f16_narrow`]), finite
    /// inputs whose f32 result overflows give the largest f32 of its sign, which narrows
    /// to the largest half as the exact value does, not the infinity. With fast float
    /// math the multiply-add as it is.
    pub(super) fn fused_sum_to_narrow(&mut self, a: V, b: V, addend: V) -> V {
        let sum = self.fmad(a, b, addend);
        if self.fast_fp() {
            return sum;
        }
        let c = self.cur;
        let product = self.s.m.bin(c, Bin::Mul, a, b);
        let minus = self.s.m.f32(0x8000_0000);
        let less = self.s.m.bin(c, Bin::Sub, minus, product);
        let product_error = self.fmad(a, b, less);
        let plain = self.s.m.bin(c, Bin::Add, product, addend);
        let plain_error = self.sum_error(product, addend, plain);
        let rest = self.s.m.bin(c, Bin::Add, plain_error, product_error);
        let apart = self.s.m.bin(c, Bin::Sub, plain, sum);
        let error = self.s.m.bin(c, Bin::Add, apart, rest);
        // A product of two normal factors too small for an f32 is zero to the host, and
        // its error with it: the side is then the product's sign. (Not beside a zero sum,
        // which has no low bit to move, nor an infinite one, which stays.)
        let zero = self.s.m.f32(0);
        let least = self.s.m.f32(f32::MIN_POSITIVE.to_bits());
        let mut under = self.s.m.cmp(c, pred::OEQ, product, zero);
        for x in [a, b] {
            let magnitude = self.unary(6, x);
            let normal = self.s.m.cmp(c, pred::OGE, magnitude, least);
            under = self.s.m.bin(c, Bin::And, under, normal);
        }
        let inf = self.s.m.f32(0x7F80_0000);
        let magnitude = self.unary(6, sum);
        let some = self.s.m.cmp(c, pred::OGT, magnitude, zero);
        let under = self.s.m.bin(c, Bin::And, under, some);
        let ends = self.s.m.cmp(c, pred::OLT, magnitude, inf);
        let under = self.s.m.bin(c, Bin::And, under, ends);
        let (ab, bb) = (self.as_int(a), self.as_int(b));
        let sign = self.s.m.bin(c, Bin::Xor, ab, bb);
        let top = self.s.m.i32(0x8000_0000);
        let sign = self.s.m.bin(c, Bin::And, sign, top);
        let least_bits = self.s.m.i32(f32::MIN_POSITIVE.to_bits());
        let side = self.s.m.bin(c, Bin::Or, sign, least_bits);
        let side = self.as_float(side);
        let error = self.s.m.select(c, under, side, error);
        let r = self.rounded_to_odd(sum, error);
        if self.mode16 != Some(3) {
            return r;
        }
        let mut finite = None;
        for x in [a, b, addend] {
            let magnitude = self.unary(6, x);
            let one = self.s.m.cmp(c, pred::OLT, magnitude, inf);
            finite = Some(match finite {
                Some(all) => self.s.m.bin(c, Bin::And, all, one),
                None => one,
            });
        }
        let magnitude = self.unary(6, sum);
        let over = self.s.m.cmp(c, pred::OEQ, magnitude, inf);
        let over = self
            .s
            .m
            .bin(c, Bin::And, over, finite.expect("three inputs"));
        let below = self.s.m.cmp(c, pred::OLT, sum, zero);
        let (most, lowest) = (self.s.m.f32(0x7F7F_FFFF), self.s.m.f32(0xFF7F_FFFF));
        let largest = self.s.m.select(c, below, lowest, most);
        self.s.m.select(c, over, largest, r)
    }

    /// `f` times `factor` as the console's output modifier scales a float result, and as
    /// `v_cubema_f32` doubles its axis: a zero or a denormal gives +0 whatever its sign,
    /// and a NaN stays as it is (docs/notes/reference-cases-on-the-card.md). With fast
    /// float math the product alone.
    pub(super) fn scaled(&mut self, f: V, factor: f32) -> V {
        let c = self.cur;
        let k = self.s.m.f32(factor.to_bits());
        let product = self.s.m.bin(c, Bin::Mul, f, k);
        if self.fast_fp() {
            return product;
        }
        let magnitude = self.unary(6, f);
        let least = self.s.m.f32(f32::MIN_POSITIVE.to_bits());
        let tiny = self.s.m.cmp(c, pred::OLT, magnitude, least);
        let zero = self.s.m.f32(0);
        let r = self.s.m.select(c, tiny, zero, product);
        let nan = self.s.m.cmp(c, pred::UNO, f, f);
        self.s.m.select(c, nan, f, r)
    }

    /// `r`, the host's quotient `1 / a` (within a few ULP), moved to the reciprocal rounded
    /// to nearest. With `a = ma * 2^i` and `r = mr * 2^j` (24-bit mantissas, the hidden bit
    /// set), `ma * mr` is near 2^46 or 2^47, both multiples of 2^32, so its low 32 bits
    /// taken as signed are `d`, the product's distance from that power of two, exactly. One
    /// ULP of `r` moves `d` by `ma`, so `d / ma` (taken as `d` times `r` scaled to `1 / ma`,
    /// powers of two only) estimates how many ULPs `r` is off; `r` steps back by that, rounded,
    /// and one check then takes the last step: `r` is the rounded reciprocal where
    /// `|2d| < ma` (never equal: `1 / a` is not a midpoint). The estimate is within a ULP even
    /// when `r` sits across a power of two from the answer. `a` outside exponents 1..=251
    /// (zero, denormals, infinities, NaN, and those whose reciprocal is near or below the
    /// smallest normal, where the host may flush it) keeps the quotient as it is
    /// ([`rcp_rounded_bits`] is the same on the CPU).
    pub(super) fn rcp_rounded(&mut self, a: V, r: V) -> V {
        let c = self.cur;
        let k = |l: &mut Self, v: u32| l.s.m.i32(v);
        let ab = self.as_int(a);
        let r0 = self.as_int(r);
        let (frac, hidden) = (k(self, 0x7F_FFFF), k(self, 0x80_0000));
        let (zero, one, k23, k255) = (k(self, 0), k(self, 1), k(self, 23), k(self, 255));
        let ma = self.s.m.bin(c, Bin::And, ab, frac);
        let ma = self.s.m.bin(c, Bin::Or, ma, hidden);
        let e = self.s.m.bin(c, Bin::LShr, ab, k23);
        let e = self.s.m.bin(c, Bin::And, e, k255);
        let e1 = self.s.m.bin(c, Bin::Sub, e, one);
        let top = k(self, RCP_EXP_MAX - 1);
        let normal = self.s.m.cmp(c, pred::IULE, e1, top);
        let mr = self.s.m.bin(c, Bin::And, r0, frac);
        let mr = self.s.m.bin(c, Bin::Or, mr, hidden);
        let d = self.s.m.bin(c, Bin::Mul, ma, mr);
        // `1 / ma` = |r| * 2^(e - 127) * 2^-23; `a`'s exponent bits as a float are 2^(e - 127)
        let (abs, exp) = (k(self, 0x7FFF_FFFF), k(self, 0x7F80_0000));
        let inv = self.s.m.bin(c, Bin::And, r0, abs);
        let inv = self.as_float(inv);
        let scale = self.s.m.bin(c, Bin::And, ab, exp);
        let scale = self.as_float(scale);
        let inv = self.s.m.bin(c, Bin::Mul, inv, scale);
        let ulp = self.s.m.f32(0x3400_0000);
        let inv = self.s.m.bin(c, Bin::Mul, inv, ulp);
        let df = self.s.m.cast(c, Cast::SiToFp, d, self.s.t.f32);
        let off = self.s.m.bin(c, Bin::Mul, df, inv);
        let off = self.unary(26, off);
        let off = self.s.m.cast(c, Cast::FpToSi, off, self.s.t.i32);
        let rb = self.s.m.bin(c, Bin::Sub, r0, off);
        let mr = self.s.m.bin(c, Bin::And, rb, frac);
        let mr = self.s.m.bin(c, Bin::Or, mr, hidden);
        let d = self.s.m.bin(c, Bin::Mul, ma, mr);
        let d2 = self.s.m.bin(c, Bin::Shl, d, one);
        let nma = self.s.m.bin(c, Bin::Sub, zero, ma);
        let high = self.s.m.cmp(c, pred::SGT, d2, ma);
        let down = self.s.m.select(c, high, one, zero);
        let rb = self.s.m.bin(c, Bin::Sub, rb, down);
        let low = self.s.m.cmp(c, pred::SLT, d2, nma);
        let up = self.s.m.select(c, low, one, zero);
        let rb = self.s.m.bin(c, Bin::Add, rb, up);
        let rb = self.s.m.select(c, normal, rb, r0);
        self.as_float(rb)
    }

    /// `f` narrowed to an f16 in the low bits as the console's 16-bit float results are:
    /// rounded as MODE's field for them says at this point ([`round16`]), toward zero
    /// where the program set that (the title does around its 16-bit interpolation), else
    /// to nearest even ([`Self::f16_bits`]). Fused half results preserve the side of
    /// rounding boundaries in their f32 intermediate (see [`Self::fused_half_sum`]).
    // shortcut: rounding toward +-infinity, or a mode not known at this point (paths that
    // set it differently join, or a write of a register), rounds to nearest even; the
    // title has neither.
    pub(super) fn f16_narrow(&mut self, f: V) -> V {
        let rtz = self.mode16 == Some(3);
        self.f16_bits(f, rtz)
    }

    /// `f` as an f16 in the low bits, rounded toward zero (`rtz`) or to nearest even, on
    /// the bits: the host's own conversion rounds as it likes (D3D lets `f32tof16` round
    /// toward zero; NVIDIA's, AMD's and WARP's do). f32 denormals read as zero (they round
    /// to a zero either way); an overflow is infinity to nearest, the largest half toward
    /// zero; a NaN keeps the top of its payload, quieted (as RDNA2 converts).
    ///
    /// With fast float math the host's conversion, one instruction, rounding
    /// as it likes ([`Self::fast_fp`]); the clean-up then takes a half
    /// widened again for the float it was narrowed from.
    pub(super) fn f16_bits(&mut self, f: V, rtz: bool) -> V {
        if self.fast_fp() {
            let i32t = self.s.t.i32;
            return self
                .s
                .op(self.cur, "legacyF32ToF16", Attr::ReadNone, i32t, 130, &[f]);
        }
        if super::super::f16native::f16_native_live() {
            return self.f16_short(f, rtz);
        }
        let c = self.cur;
        let x = self.as_int(f);
        let k = |l: &mut Self, v: u32| l.s.m.i32(v);
        let (k13, k16, k31) = (k(self, 13), k(self, 16), k(self, 31));
        let t = self.s.m.bin(c, Bin::LShr, x, k16);
        let m = k(self, 0x8000);
        let sign = self.s.m.bin(c, Bin::And, t, m);
        let m = k(self, 0x7FFF_FFFF);
        let a = self.s.m.bin(c, Bin::And, x, m);
        // Normal halves: the exponent rebased, the mantissa rounded.
        let bias = k(self, 0x3800_0000);
        let rebased = self.s.m.bin(c, Bin::Sub, a, bias);
        let normal = if rtz {
            self.s.m.bin(c, Bin::LShr, rebased, k13)
        } else {
            let one = k(self, 1);
            let lsb = self.s.m.bin(c, Bin::LShr, rebased, k13);
            let lsb = self.s.m.bin(c, Bin::And, lsb, one);
            let half = k(self, 0xFFF);
            let up = self.s.m.bin(c, Bin::Add, rebased, half);
            let up = self.s.m.bin(c, Bin::Add, up, lsb);
            self.s.m.bin(c, Bin::LShr, up, k13)
        };
        let (inf, big) = (k(self, 0x7C00), k(self, if rtz { 0x7BFF } else { 0x7C00 }));
        let over = self.s.m.cmp(c, pred::IUGE, normal, inf);
        let normal = self.s.m.select(c, over, big, normal);
        let infinity = k(self, 0x7F80_0000);
        let is_inf = self.s.m.cmp(c, pred::EQ, a, infinity);
        let normal = self.s.m.select(c, is_inf, inf, normal);
        // Denormal halves: the mantissa shifted into units of 2^-24.
        let k23 = k(self, 23);
        let e = self.s.m.bin(c, Bin::LShr, a, k23);
        let k126 = k(self, 126);
        let s = self.s.m.bin(c, Bin::Sub, k126, e);
        let far = self.s.m.cmp(c, pred::IUGT, s, k31);
        let s = self.s.m.select(c, far, k31, s);
        let (frac, hidden, zero) = (k(self, 0x7F_FFFF), k(self, 0x80_0000), k(self, 0));
        let mant = self.s.m.bin(c, Bin::And, a, frac);
        let mant = self.s.m.bin(c, Bin::Or, mant, hidden);
        let f32_denormal = self.s.m.cmp(c, pred::EQ, e, zero);
        let mant = self.s.m.select(c, f32_denormal, zero, mant);
        let q = self.s.m.bin(c, Bin::LShr, mant, s);
        let den = if rtz {
            q
        } else {
            let one = k(self, 1);
            let s1 = self.s.m.bin(c, Bin::Sub, s, one);
            let half = self.s.m.bin(c, Bin::LShr, mant, s1);
            let half = self.s.m.bin(c, Bin::And, half, one);
            let below = self.s.m.bin(c, Bin::Shl, one, s1);
            let below = self.s.m.bin(c, Bin::Sub, below, one);
            let rest = self.s.m.bin(c, Bin::And, mant, below);
            let rest = self.s.m.cmp(c, pred::NE, rest, zero);
            let rest = self.s.m.cast(c, Cast::ZExt, rest, self.s.t.i32);
            let lsb = self.s.m.bin(c, Bin::And, q, one);
            let tie = self.s.m.bin(c, Bin::Or, rest, lsb);
            let up = self.s.m.bin(c, Bin::And, half, tie);
            self.s.m.bin(c, Bin::Add, q, up)
        };
        let min_normal = k(self, 0x3880_0000);
        let small = self.s.m.cmp(c, pred::IULT, a, min_normal);
        let r = self.s.m.select(c, small, den, normal);
        let is_nan = self.s.m.cmp(c, pred::IUGT, a, infinity);
        let payload = self.s.m.bin(c, Bin::LShr, a, k13);
        let (low10, quiet) = (k(self, 0x3FF), k(self, 0x7E00));
        let payload = self.s.m.bin(c, Bin::And, payload, low10);
        let nan = self.s.m.bin(c, Bin::Or, payload, quiet);
        let r = self.s.m.select(c, is_nan, nan, r);
        self.s.m.bin(c, Bin::Or, r, sign)
    }

    /// `TEMPO_F16_NATIVE=1`: [`Self::f16_bits`]'s result by a shorter sequence of operations
    /// D3D fixes exactly (integers, bit casts, `Round_ne`/`Round_z` to an integer, `fptoui`
    /// of an integer under 2^11): the normal halves as there; below the smallest normal half
    /// `fptoui(round(|x| * 2^24))`, the product made exactly by adding 24 to the exponent
    /// field; the NaN as there. Proof: [`super::super::f16native`]'s tests (every half, a sample
    /// of f32, every f32 behind `--ignored`).
    pub(super) fn f16_short(&mut self, f: V, rtz: bool) -> V {
        let c = self.cur;
        let x = self.as_int(f);
        let k = |l: &mut Self, v: u32| l.s.m.i32(v);
        let (k13, k16) = (k(self, 13), k(self, 16));
        let t = self.s.m.bin(c, Bin::LShr, x, k16);
        let m = k(self, 0x8000);
        let sign = self.s.m.bin(c, Bin::And, t, m);
        let m = k(self, 0x7FFF_FFFF);
        let a = self.s.m.bin(c, Bin::And, x, m);
        // Normal halves: the exponent rebased, the mantissa rounded.
        let bias = k(self, 0x3800_0000);
        let rebased = self.s.m.bin(c, Bin::Sub, a, bias);
        let normal = if rtz {
            self.s.m.bin(c, Bin::LShr, rebased, k13)
        } else {
            let one = k(self, 1);
            let lsb = self.s.m.bin(c, Bin::LShr, rebased, k13);
            let lsb = self.s.m.bin(c, Bin::And, lsb, one);
            let half = k(self, 0xFFF);
            let up = self.s.m.bin(c, Bin::Add, rebased, half);
            let up = self.s.m.bin(c, Bin::Add, up, lsb);
            self.s.m.bin(c, Bin::LShr, up, k13)
        };
        let inf = k(self, 0x7C00);
        let over = self.s.m.cmp(c, pred::IUGE, normal, inf);
        let infinity = k(self, 0x7F80_0000);
        let normal = if rtz {
            // An overflow is the largest half toward zero; an infinity stays one.
            let big = k(self, 0x7BFF);
            let normal = self.s.m.select(c, over, big, normal);
            let is_inf = self.s.m.cmp(c, pred::EQ, a, infinity);
            self.s.m.select(c, is_inf, inf, normal)
        } else {
            // (to nearest an infinity is past the largest half too)
            self.s.m.select(c, over, inf, normal)
        };
        // Below the smallest normal half: |x| * 2^24 (exact: the exponent field moved up by
        // 24), rounded to an integer, is the half's bits; an f32 denormal gives 0.
        let scale = k(self, 0x0C00_0000);
        let scaled = self.s.m.bin(c, Bin::Add, a, scale);
        let scaled = self.as_float(scaled);
        // (DXIL unary 29 Round_z, 26 Round_ne)
        let scaled = self.unary(if rtz { 29 } else { 26 }, scaled);
        let den = self.s.m.cast(c, Cast::FpToUi, scaled, self.s.t.i32);
        let min_normal = k(self, 0x3880_0000);
        let small = self.s.m.cmp(c, pred::IULT, a, min_normal);
        let r = self.s.m.select(c, small, den, normal);
        // NaN: the top of its payload, quieted (as the emulation, as RDNA2 converts).
        let is_nan = self.s.m.cmp(c, pred::IUGT, a, infinity);
        let payload = self.s.m.bin(c, Bin::LShr, a, k13);
        let (low10, quiet) = (k(self, 0x3FF), k(self, 0x7E00));
        let payload = self.s.m.bin(c, Bin::And, payload, low10);
        let nan = self.s.m.bin(c, Bin::Or, payload, quiet);
        let r = self.s.m.select(c, is_nan, nan, r);
        self.s.m.bin(c, Bin::Or, r, sign)
    }

    /// `(a >> off[4:0]) & ((1 << width) - 1)`, sign-extended from the field's
    /// top bit when `signed`; widths from 32 on take every bit. A signed
    /// field that runs past bit 31 extends from bit 31, as the hardware
    /// does: the shift is arithmetic then.
    pub(super) fn bfe(&mut self, a: V, off: V, width: V, signed: bool) -> V {
        if levers::bfe_native_on() {
            return self.bfe_native(a, off, width, signed);
        }
        let c = self.cur;
        let (k31, k32, zero, one, ones) = (
            self.s.m.i32(31),
            self.s.m.i32(32),
            self.s.m.i32(0),
            self.s.m.i32(1),
            self.s.m.i32(u32::MAX),
        );
        let off = self.s.m.bin(c, Bin::And, off, k31);
        let shift = if signed { Bin::AShr } else { Bin::LShr };
        let shifted = self.s.m.bin(c, shift, a, off);
        let full = self.s.m.cmp(c, pred::IUGE, width, k32);
        let w = self.s.m.bin(c, Bin::And, width, k31);
        let mask = self.s.m.bin(c, Bin::Shl, one, w);
        let mask = self.s.m.bin(c, Bin::Sub, mask, one);
        let mask = self.s.m.select(c, full, ones, mask);
        let r = self.s.m.bin(c, Bin::And, shifted, mask);
        if !signed {
            return r;
        }
        // Sign-extend a field narrower than 32 bits (none for width 0).
        let left = self.s.m.bin(c, Bin::Sub, k32, w);
        let left = self.s.m.bin(c, Bin::And, left, k31);
        let t = self.s.m.bin(c, Bin::Shl, r, left);
        let t = self.s.m.bin(c, Bin::AShr, t, left);
        let is0 = self.s.m.cmp(c, pred::EQ, w, zero);
        let keep = self.s.m.bin(c, Bin::Or, full, is0);
        self.s.m.select(c, keep, r, t)
    }

    /// Whether an f32 value is NaN, tested in integer arithmetic so host
    /// drivers (such as NVIDIA) do not fold `fcmp uno` away under fast-math.
    pub(super) fn is_nan_f32(&mut self, f: V) -> V {
        let c = self.cur;
        let bits = self.as_int(f);
        let mask = self.s.m.i32(0x7FFF_FFFF);
        let abs = self.s.m.bin(c, Bin::And, bits, mask);
        let inf = self.s.m.i32(0x7F80_0000);
        self.s.m.cmp(c, pred::IUGT, abs, inf)
    }

    /// The median of three. With a NaN among them the hardware gives the
    /// minimum of the three instead (the host's minimum skips NaNs, so that
    /// is the smallest number among them).
    ///
    /// With fast float math ([`Self::fast_fp`]) no operand is taken for a
    /// NaN: the median alone, and with two finite constants among the three
    /// a clamp between them (a saturate for 0 and 1).
    pub(super) fn med3(&mut self, a: V, b: V, third: V) -> V {
        if self.fast_fp() {
            let fa = self.s.m.f32_value(a).filter(|x| x.is_finite());
            let fb = self.s.m.f32_value(b).filter(|x| x.is_finite());
            let fc = self.s.m.f32_value(third).filter(|x| x.is_finite());
            let clamp_pair = match (fa, fb, fc) {
                (Some(x), Some(y), _) => Some((third, (a, x), (b, y))),
                (Some(x), _, Some(y)) => Some((b, (a, x), (third, y))),
                (_, Some(x), Some(y)) => Some((a, (b, x), (third, y))),
                _ => None,
            };
            if let Some((x, (v0, f0), (v1, f1))) = clamp_pair {
                let ((lo_v, lo_f), (hi_v, hi_f)) = if f0 <= f1 {
                    ((v0, f0), (v1, f1))
                } else {
                    ((v1, f1), (v0, f0))
                };
                if lo_f == 0.0 && hi_f == 1.0 {
                    return self.unary(7, x);
                }
                let t = self.binary(35, x, lo_v);
                return self.binary(36, t, hi_v);
            }
            let lo = self.binary(36, a, b);
            let hi = self.binary(35, a, b);
            let t = self.binary(36, hi, third);
            return self.binary(35, lo, t);
        }
        let c = self.cur;
        let lo = self.binary(36, a, b);
        let hi = self.binary(35, a, b);
        let t = self.binary(36, hi, third);
        let median = self.binary(35, lo, t);
        let least = self.binary(36, lo, third);
        let nan_a = self.is_nan_f32(a);
        let nan_b = self.is_nan_f32(b);
        let nan_3 = self.is_nan_f32(third);
        let nan_ab = self.s.m.bin(c, Bin::Or, nan_a, nan_b);
        let nan = self.s.m.bin(c, Bin::Or, nan_ab, nan_3);
        self.s.m.select(c, nan, least, median)
    }

    /// `a - floor(a)`, which on the hardware never reaches 1.0: where it
    /// would round to it (a tiny negative `a`), the result is `below_one`,
    /// the largest value under 1.0 in the operation's width. Hosts differ
    /// here (some give 1.0). Comparing against a `threshold` distinct from
    /// `below_one` prevents drivers (observed on NVIDIA) from folding
    /// `r > k ? k : r` into `minNum` (`FMNMX`) and swallowing NaN.
    pub(super) fn fract(&mut self, a: V, threshold: f32, below_one: f32) -> V {
        let c = self.cur;
        let r = self.unary(22, a);
        let limit = self.s.m.f32(threshold.to_bits());
        let k = self.s.m.f32(below_one.to_bits());
        let over = self.s.m.cmp(c, pred::OGE, r, limit);
        self.s.m.select(c, over, k, r)
    }

    /// Sine, or cosine, of an angle in turns, as the hardware takes it. The
    /// whole turns are taken off first (`x - round_even(x)`, exact, within
    /// half a turn), so a large angle keeps its fraction; scaling to radians
    /// first rounds it away. A zero passes unreduced (the sine of -0 is -0).
    /// The sine of a half turn and the cosine of a quarter turn are exactly
    /// +0 on the hardware, where the host's function of the rounded angle
    /// gives about 1e-7. Infinities and NaN give NaN.
    /// shortcut: below 2^-12 turns the hardware scales by a slightly
    /// different constant than 2π (a last-place difference).
    ///
    /// With fast float math ([`Self::fast_fp`]) the host's function of the
    /// reduced angle alone: a zero's sign and the two exact zeros are let go.
    pub(super) fn trig_turns(&mut self, x: V, cosine: bool) -> V {
        let c = self.cur;
        let zero = self.s.m.f32(0);
        let whole = self.unary(26, x);
        let part = self.s.m.bin(c, Bin::Sub, x, whole);
        if self.fast_fp() {
            let k = self.s.m.f32(TWO_PI.to_bits());
            let angle = self.s.m.bin(c, Bin::Mul, part, k);
            return self.unary(if cosine { 12 } else { 13 }, angle);
        }
        let is_zero = self.s.m.cmp(c, pred::OEQ, x, zero);
        let part = self.s.m.select(c, is_zero, x, part);
        let k = self.s.m.f32(TWO_PI.to_bits());
        let angle = self.s.m.bin(c, Bin::Mul, part, k);
        let r = self.unary(if cosine { 12 } else { 13 }, angle);
        let at = if cosine { 0.25f32 } else { 0.5 };
        let at = self.s.m.f32(at.to_bits());
        let size = self.unary(6, part);
        let exact = self.s.m.cmp(c, pred::OEQ, size, at);
        self.s.m.select(c, exact, zero, r)
    }

    /// The high dword of a 32 × 32-bit product.
    pub(super) fn mul_hi(&mut self, a: V, b: V, signed: bool) -> V {
        let c = self.cur;
        let i64t = self.s.m.int(64);
        let ext = if signed { Cast::SExt } else { Cast::ZExt };
        let a = self.s.m.cast(c, ext, a, i64t);
        let b = self.s.m.cast(c, ext, b, i64t);
        let m = self.s.m.bin(c, Bin::Mul, a, b);
        let k32 = self.s.m.int_const(i64t, 32);
        let hi = self.s.m.bin(c, Bin::LShr, m, k32);
        self.s.flags |= flags::INT64;
        self.s.m.cast(c, Cast::Trunc, hi, self.s.t.i32)
    }

    /// `0 × anything = 0`, as in D3D9: the product of sources 0 and 1 of `inst`, `a`
    /// and `b` as [`Self::fsrc`] reads them.
    ///
    /// A source multiplied by itself is the plain product, which gives the same bits for
    /// every value: the legacy rule gives +0 where `x == 0` holds (±0, and a denormal
    /// where the host's compare flushes it), and there `x × x` is +0 too (a denormal's
    /// square is below half the least denormal, so +0 to nearest whether the host
    /// flushes or not); everywhere else the legacy product is the plain one.
    pub(super) fn legacy_mul(&mut self, inst: &Inst, a: V, b: V) -> V {
        let c = self.cur;
        if self.same_fsrc(inst, 0, 1) {
            return self.s.m.bin(c, Bin::Mul, a, a);
        }
        if let Some(r) = self.legacy_mul_lever(a, b) {
            return r;
        }
        // The host's product where it gives the legacy one (`bitcode::opt::MUL`; from vodka
        // v0.7.6 `crates/larp-shader/src/emit/lower.rs`, `legacy_mul`, its `FAST_MUL_LEGACY`
        // and `CLASS_CONE_MUL`): the two differ where one factor is a zero and the other an
        // infinity or a NaN, so with neither factor made by an operation that gives those
        // the plain product stands, and with one such factor only the other's zero is
        // tested (a finite factor times a zero is a zero already). A program that tests
        // float classes keeps the exact form here, and the clean-up takes the plain product
        // where no such test, and no output that stays exact, reads it
        // (`Module::note_class_product`).
        let mul = super::super::shader_opt() & super::super::bitcode::opt::MUL != 0;
        let (wild_a, wild_b) = if mul {
            (
                self.s.m.may_be_non_finite(a, 3),
                self.s.m.may_be_non_finite(b, 3),
            )
        } else {
            (true, true)
        };
        let m = self.s.m.bin(c, Bin::Mul, a, b);
        if !self.class_check {
            if !wild_a && !wild_b {
                return m;
            }
            if wild_a != wild_b {
                let tame = if wild_a { b } else { a };
                if self
                    .s
                    .m
                    .float_k(tame)
                    .is_some_and(|k| k.is_finite() && k != 0.0)
                {
                    return m;
                }
                let zero = self.s.m.f32(0);
                let z = self.s.m.cmp(c, pred::OEQ, tame, zero);
                return self.s.m.select(c, z, zero, m);
            }
        }
        let zero = self.s.m.f32(0);
        let az = self.s.m.cmp(c, pred::OEQ, a, zero);
        let bz = self.s.m.cmp(c, pred::OEQ, b, zero);
        let z = self.s.m.bin(c, Bin::Or, az, bz);
        let product = self.s.m.select(c, z, zero, m);
        if !wild_a && !wild_b {
            self.s.m.note_class_product(product);
        }
        product
    }

    // ---- lane booleans ----

    /// The code of lane boolean `b` in DXIL block `at`, made from its form in
    /// [`Reordered`] (where a nested guard is its parent's and one atom more), or as
    /// the structurisation has it once that table is full.
    pub(super) fn boolean(&mut self, b: Bool, at: usize) -> Result<V, Why> {
        let st = self.x.st;
        match self.reordered.import(&st.bools, b) {
            Some(r) => self.lowered(r, true, at),
            None => self.lowered(b, false, at),
        }
    }

    /// The code of `b`, a node of [`Self::reordered`] (`reordered`) or of the
    /// structurisation's table, node by node: a node's code is made once per block.
    pub(super) fn lowered(&mut self, b: Bool, reordered: bool, at: usize) -> Result<V, Why> {
        if b == Bool::TRUE || b == Bool::FALSE {
            return Ok(self.s.m.bool(b == Bool::TRUE));
        }
        if let Some(&v) = self.bools.get(&(at, reordered, b)) {
            return Ok(v);
        }
        let node = if reordered {
            self.reordered.node(b)
        } else {
            self.x.st.bools.node(b)
        };
        let (atom, lo, hi) = node.expect("not a constant");
        let a = self.atom(atom, at)?;
        let m = &mut self.s.m;
        let v = match (lo, hi) {
            (Bool::FALSE, Bool::TRUE) => a,
            (Bool::TRUE, Bool::FALSE) => {
                let t = m.bool(true);
                m.bin(at, Bin::Xor, a, t)
            }
            (Bool::FALSE, h) => {
                let h = self.lowered(h, reordered, at)?;
                self.s.m.bin(at, Bin::And, a, h)
            }
            (l, Bool::TRUE) => {
                let l = self.lowered(l, reordered, at)?;
                self.s.m.bin(at, Bin::Or, a, l)
            }
            (l, h) => {
                let l = self.lowered(l, reordered, at)?;
                let h = self.lowered(h, reordered, at)?;
                self.s.m.select(at, a, h, l)
            }
        };
        self.bools.insert((at, reordered, b), v);
        Ok(v)
    }

    pub(super) fn atom(&mut self, atom: Atom, at: usize) -> Result<V, Why> {
        match atom {
            Atom::Lane(v) => self.lane_bits.get(&v).copied().ok_or_else(|| {
                self.lane_fail
                    .get(&v)
                    .copied()
                    .unwrap_or("a lane mask from a carry")
            }),
            Atom::Uniform(v) => match self.get(v)? {
                Val::Bit(x) => Ok(x),
                Val::I32(x) => {
                    let z = self.s.m.i32(0);
                    Ok(self.s.m.cmp(at, pred::NE, x, z))
                }
                Val::Missing(w) => Err(w),
            },
            Atom::Phi(id) => {
                if let Some(&v) = self.mask_phis.get(&id) {
                    return Ok(v);
                }
                let &(b, i) = self
                    .phi_at
                    .get(&id)
                    .ok_or("a lane-mask join without a phi")?;
                let blk = self.block[b].ok_or("an unreachable join")?;
                let v = self.s.m.phi(blk, self.s.t.i1);
                self.mask_phis.insert(id, v);
                self.pending_masks.push((v, b, i));
                Ok(v)
            }
            // shortcut: "some lane of the quad is set" is taken as true: the
            // lanes it adds only feed derivatives, and exports keep their own
            // masks. Wrong if such a section had a side effect.
            Atom::Quad(_) => Ok(self.s.m.bool(true)),
            Atom::QuadLive(v) => self.quad_live(v),
            // With console lanes, a mask held as a number is the console's:
            // the lane tests its own bit, lanes 32-63 in the high dword the
            // use reads. A dword with no number refuses the program.
            Atom::Opaque(lo, hi) if self.console_lanes => {
                let word = |l: &mut Self, v: Value| match l.get(v)? {
                    Val::I32(x) => Ok(x),
                    _ => Err("an opaque lane mask"),
                };
                let lo = word(self, lo)?;
                let hi = if self.x.native.wave64 {
                    Some(word(self, hi)?)
                } else {
                    None
                };
                Ok(self.lane_bit(at, lo, hi))
            }
            Atom::Constant(k) if self.console_lanes => {
                let lo = self.s.m.i32(k as u32);
                let hi = self.s.m.i32((k >> 32) as u32);
                Ok(self.lane_bit(at, lo, Some(hi)))
            }
            Atom::Opaque(..) => Err("an opaque lane mask"),
            Atom::Constant(_) => Err("a constant lane mask"),
        }
    }
}
