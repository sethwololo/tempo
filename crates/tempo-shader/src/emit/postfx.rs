//! The PostFX effects left out on request, each off without its switch: the composite's
//! vignette guard (`TEMPO_NO_VIGNETTE=1`, with the tint test of `by_hash/no_vignette.rs`), its
//! whole-screen overlay (`TEMPO_NO_SCREEN_OVERLAY=1`), the screen gradient behind the dark edges
//! (`TEMPO_NO_SCREEN_GRADIENT=1`), depth of field (`TEMPO_NO_DOF=1`: the circle of confusion
//! each depth of field program works out is made 0) and heat haze (`TEMPO_NO_HEAT_HAZE=1`: the
//! programs' own way for no haze is always taken). Ported from Darner (TrustNo1/Darner PR
//! #483 by theforgotten669, GPL-3.0: `darner-shader` `emit/postfx.rs`; the gradient after
//! ZiZc3's "No Dark Edges"); heat haze from vodka (skuza-oss/vodka, GPL-3.0-or-later:
//! `crates/larp-shader/src/emit/postfx.rs`).
//!
//! The console code is patched before translation, and only where a program has exactly the
//! shape looked for; any other is left as it is. The words are found in the program as stored
//! ([`NativeProgram::postfx`], filled by `emit::translated_program`) and written over its code
//! after the rules by hash ([`NativeProgram::patched_code`]); [`super::rules_for`] digests them,
//! so only a program they change gets a cache key of its own, and only with its switch on.
//! (Two of the switches also have rules by hash: `TEMPO_NO_VIGNETTE` the vignette's tint test,
//! `TEMPO_NO_SCREEN_GRADIENT` the gradient of the six composites with a displacement map, whose
//! shape the finder here does not match: `by_hash/no_vignette.rs`,
//! `by_hash/no_screen_gradient_dm.rs`.)

use crate::gfx10::{self, Fields, Operand};
use crate::native::{HwStage, NativeProgram};

/// Which effects a translation leaves out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Strips {
    pub vignette: bool,
    pub overlay: bool,
    pub gradient: bool,
    pub dof: bool,
    pub heat_haze: bool,
}

impl Strips {
    fn any(self) -> bool {
        self != Strips::default()
    }
}

/// The switches, read once: `TEMPO_NO_VIGNETTE`, `TEMPO_NO_SCREEN_OVERLAY`,
/// `TEMPO_NO_SCREEN_GRADIENT`, `TEMPO_NO_DOF`, `TEMPO_NO_HEAT_HAZE`, each on at `1`.
pub(super) fn asked() -> Strips {
    static ASKED: std::sync::OnceLock<Strips> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| {
        let on = |name: &str| std::env::var_os(name).is_some_and(|v| v == "1");
        Strips {
            vignette: on("TEMPO_NO_VIGNETTE"),
            overlay: on("TEMPO_NO_SCREEN_OVERLAY"),
            gradient: on("TEMPO_NO_SCREEN_GRADIENT"),
            dof: on("TEMPO_NO_DOF"),
            heat_haze: on("TEMPO_NO_HEAT_HAZE"),
        }
    })
}

/// `s_cbranch_scc1 +83` and the `s_branch +83` that replaces it.
const GUARD: u32 = 0xbf85_0053;
const ALWAYS: u32 = 0xbf82_0053;

/// The vignette's guard (`PS_Composite*` and `PS_LateComposite` share an
/// inline `ApplyVignette` block behind one constant): `s_buffer_load_dwordx4 s[d:d+3], _, 544` ; `s_waitcnt` ;
/// `s_cmp_eq_u32 s[d+3], 0` ; `s_cbranch_scc1 +83`. The branch's byte offset.
fn vignette_branch(native: &NativeProgram) -> Option<(usize, u32)> {
    if native.stage != HwStage::Ps {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    insns.windows(4).find_map(|w| {
        let [load, wait, cmp, branch] = w else {
            return None;
        };
        if load.name() != Some("s_buffer_load_dwordx4")
            || wait.name() != Some("s_waitcnt")
            || cmp.name() != Some("s_cmp_eq_u32")
            || branch.name() != Some("s_cbranch_scc1")
            || branch.words.first().copied() != Some(GUARD)
        {
            return None;
        }
        let Fields::Smem {
            data: Some(Operand::Scalar { code: d, dwords: 4 }),
            offset: 544,
            ..
        } = load.fields(native.wave64)
        else {
            return None;
        };
        let Fields::Sop { src, .. } = cmp.fields(native.wave64) else {
            return None;
        };
        let weight = [
            Operand::Scalar {
                code: d.saturating_add(3),
                dwords: 1,
            },
            Operand::Const(128),
        ];
        (src.as_slice() == weight).then_some((branch.offset, ALWAYS))
    })
}

/// The PostFX composite's screen overlay (`DARNER_NO_SCREEN_OVERLAY=1`): in
/// `PS_Composite_97148495`, after the night tint, a whole-screen texture is
/// sampled at the pixel's place (its window from the constants at 1168,
/// 0x490) and blended over the colour by the weight at 1164 (0x48c), whose
/// dword it loads with the three before it at 1152 (0x480):
/// `s_buffer_load_dwordx4 s[d:d+3], _, offset=1152` ... `s_cmp_eq_u32
/// s[d+3], 0` ... `s_cbranch_scc1` over the blend. Returns the branch's byte
/// offset and an unconditional `s_branch` to the same place, so the blend
/// is always left out (as when the title's weight is 0). Between the compare
/// and the branch only vector instructions and waits may come (nothing else
/// writes SCC).
fn find_postfx_overlay_branch(native: &NativeProgram) -> Option<(usize, u32)> {
    if native.stage != HwStage::Ps {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    let load = insns.iter().position(|i| {
        i.name() == Some("s_buffer_load_dwordx4")
            && matches!(
                i.fields(native.wave64),
                Fields::Smem {
                    data: Some(Operand::Scalar { dwords: 4, .. }),
                    offset: 1152,
                    ..
                }
            )
    })?;
    let Fields::Smem {
        data: Some(Operand::Scalar { code: d, .. }),
        ..
    } = insns[load].fields(native.wave64)
    else {
        return None;
    };
    let weight = [
        Operand::Scalar {
            code: d.saturating_add(3),
            dwords: 1,
        },
        Operand::Const(128),
    ];
    let cmp = load
        + insns[load..].iter().position(|i| {
            i.name() == Some("s_cmp_eq_u32") && matches!(i.fields(native.wave64), Fields::Sop { ref src, .. } if src.as_slice() == weight)
        })?;
    for i in &insns[cmp + 1..] {
        match i.name() {
            Some("s_cbranch_scc1") => {
                let word = *i.words.first()?;
                return Some((i.offset, 0xbf82_0000 | (word & 0xffff)));
            }
            Some(name) if name.starts_with("v_") || name == "s_waitcnt" || name == "s_nop" => {}
            _ => return None,
        }
    }
    None
}

/// The PostFX composite's screen gradient (`DARNER_NO_SCREEN_GRADIENT=1`,
/// the timecycle's `postfx_grad_*`: at night its top is multiplied by 0.1
/// and its bottom by 0.3, with a part the card works out from the picture;
/// the "dark edges" patch takes away). In
/// `PS_Composite*_97148495` a colour from top to bottom (constants from
/// 0x290, sixteen dwords; lerps on the pixel's height, `v_fmac_f32 g, x,
/// v5`) and one from left to right (from 0x2d0; lerps on its width, `...,
/// v4`) are made at the pixel's place, and before the first
/// `s_cbranch_scc1` after the second load the scene's colour is multiplied
/// by both, a channel at a time, in six one-word `v_mul_legacy_f32` (in a
/// row in some variants, among other instructions in others): `a = gv * c`
/// (`gv` last written by a lerp on v5, `c` not) and `a' = a * gh` (`a` last
/// written by one of those, `gh` by a lerp on v4). Returns the six
/// instructions' byte offsets and their replacements, the same multiplies
/// by 1.0 (`a = 1.0 * c`, `a' = 1.0 * a`), so the colour goes on unchanged.
/// Anything else (not three of each, a product taken twice) is left alone.
fn find_postfx_gradient_muls(native: &NativeProgram) -> Option<[(usize, u32); 6]> {
    if native.stage != HwStage::Ps {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    let load16 = |i: &gfx10::Instruction, at: i32| {
        i.name() == Some("s_buffer_load_dwordx16")
            && matches!(i.fields(native.wave64), Fields::Smem { data: Some(Operand::Scalar { dwords: 16, .. }), offset, .. } if offset == at)
    };
    let start = insns.iter().position(|i| load16(i, 0x290))?;
    let horizontal = start + insns[start..].iter().position(|i| load16(i, 0x2d0))?;
    let end = horizontal
        + insns[horizontal..]
            .iter()
            .position(|i| i.name() == Some("s_cbranch_scc1"))?;
    let last_writer = |k: usize, r: u32| (start..k).rev().find(|&j| writes_vgpr(&insns[j], r));
    let lerp_on = |k: usize, r: u32, uv: u32| {
        last_writer(k, r).is_some_and(|j| matches!(insns[j].words.as_slice(), &[w] if w >> 25 == 0x2b && (w >> 9) & 0xff == uv))
    };
    // (vdst, vsrc1, src0 as a VGPR) of a one-word VOP2 v_mul_legacy_f32.
    let mul = |i: &gfx10::Instruction| -> Option<(u32, u32, u32)> {
        let &[w] = i.words.as_slice() else {
            return None;
        };
        let src0 = w & 0x1ff;
        (i.name() == Some("v_mul_legacy_f32") && w >> 25 == 0x07 && src0 >= 256)
            .then(|| ((w >> 17) & 0xff, (w >> 9) & 0xff, src0 - 256))
    };
    let mut firsts: Vec<(usize, u32, u32)> = Vec::new();
    let mut seconds: Vec<(usize, u32, u32, usize)> = Vec::new();
    for k in horizontal..end {
        let Some((d, s1, s0)) = mul(&insns[k]) else {
            continue;
        };
        let pair = [(s0, s1), (s1, s0)];
        if let Some(&(_, c)) = pair
            .iter()
            .find(|&&(g, c)| lerp_on(k, g, 5) && !lerp_on(k, c, 5))
        {
            firsts.push((k, d, c));
        } else if let Some((a, j)) = pair.iter().find_map(|&(a, h)| {
            let j = last_writer(k, a)?;
            (lerp_on(k, h, 4) && firsts.iter().any(|f| f.0 == j)).then_some((a, j))
        }) {
            seconds.push((k, d, a, j));
        }
    }
    if firsts.len() != 3 || seconds.len() != 3 {
        return None;
    }
    let mut paired: Vec<usize> = seconds.iter().map(|s| s.3).collect();
    paired.sort_unstable();
    paired.dedup();
    if paired.len() != 3 {
        return None;
    }
    const ONE: u32 = 0xf2; // the inline constant 1.0
    let op = |vdst: u32, vsrc1: u32| 0x0e00_0000 | (vdst << 17) | (vsrc1 << 9) | ONE;
    let mut out = [(0, 0); 6];
    for (n, (k, d, src)) in firsts
        .iter()
        .copied()
        .chain(seconds.iter().map(|&(k, d, a, _)| (k, d, a)))
        .enumerate()
    {
        out[n] = (insns[k].offset, op(d, src));
    }
    Some(out)
}

/// The local-exposure grid's copy of the screen gradient: the PostFX
/// composite picks its local exposure out of a bilateral grid by the
/// brightness of its colour after the gradient, and
/// `BilateralGrid:CS_ComputeLuminanceBilateralGrid_fd055897` builds that grid
/// from the scene multiplied by the same gradient (worked out again from the
/// same constants and lerped on the pixel's place). With the gradient taken
/// out of the composite alone the brightness looked up is not the one the
/// grid was built from: blocks of the grid's size, lighter or darker, show
/// wherever bright and dark meet (the sky at trees, poles, clouds and the
/// sun; seen 2026-11-30). So it is taken out here too: three
/// `v_mul_legacy_f32 a = g * c` (`c` last written by an image sample, `g` by
/// a one-word `v_fmac_f32` lerp on one register) and three `a' = a * h` (`a`
/// one of those products, `h` a lerp on another register) in the program,
/// made multiplies by 1.0 as in [`find_postfx_gradient_muls`]. Anything else
/// is left alone.
fn find_grid_gradient_muls(native: &NativeProgram) -> Option<[(usize, u32); 6]> {
    if native.stage != HwStage::Cs {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    let last_writer = |k: usize, r: u32| (0..k).rev().find(|&j| writes_vgpr(&insns[j], r));
    // The register a one-word `v_fmac_f32` that last wrote `r` lerps on.
    let lerp_on = |k: usize, r: u32| {
        last_writer(k, r).and_then(|j| match insns[j].words.as_slice() {
            &[w] if w >> 25 == 0x2b => Some((w >> 9) & 0xff),
            _ => None,
        })
    };
    let sampled = |k: usize, r: u32| {
        last_writer(k, r).is_some_and(|j| insns[j].words.first().is_some_and(|w| w >> 26 == 0x3c))
    };
    let mul = |i: &gfx10::Instruction| -> Option<(u32, u32, u32)> {
        let &[w] = i.words.as_slice() else {
            return None;
        };
        let src0 = w & 0x1ff;
        (i.name() == Some("v_mul_legacy_f32") && w >> 25 == 0x07 && src0 >= 256)
            .then(|| ((w >> 17) & 0xff, (w >> 9) & 0xff, src0 - 256))
    };
    // (index, vdst, colour, lerp register) and (index, vdst, product, its first's index, lerp register).
    let mut firsts: Vec<(usize, u32, u32, u32)> = Vec::new();
    let mut seconds: Vec<(usize, u32, u32, usize, u32)> = Vec::new();
    for k in 0..insns.len() {
        let Some((d, s1, s0)) = mul(&insns[k]) else {
            continue;
        };
        let pair = [(s0, s1), (s1, s0)];
        if let Some((c, x)) = pair
            .iter()
            .find_map(|&(g, c)| Some((c, lerp_on(k, g).filter(|_| sampled(k, c))?)))
        {
            firsts.push((k, d, c, x));
        } else if let Some((a, j, y)) = pair.iter().find_map(|&(a, h)| {
            let j = last_writer(k, a)?;
            firsts.iter().any(|f| f.0 == j).then_some(())?;
            Some((a, j, lerp_on(k, h)?))
        }) {
            seconds.push((k, d, a, j, y));
        }
    }
    if firsts.len() != 3 || seconds.len() != 3 {
        return None;
    }
    let (x, y) = (firsts[0].3, seconds[0].4);
    if x == y || firsts.iter().any(|f| f.3 != x) || seconds.iter().any(|s| s.4 != y) {
        return None;
    }
    let mut paired: Vec<usize> = seconds.iter().map(|s| s.3).collect();
    paired.sort_unstable();
    paired.dedup();
    if paired.len() != 3 {
        return None;
    }
    const ONE: u32 = 0xf2; // the inline constant 1.0
    let op = |vdst: u32, vsrc1: u32| 0x0e00_0000 | (vdst << 17) | (vsrc1 << 9) | ONE;
    let mut out = [(0, 0); 6];
    for (n, (k, d, src)) in firsts
        .iter()
        .map(|&(k, d, c, _)| (k, d, c))
        .chain(seconds.iter().map(|&(k, d, a, _, _)| (k, d, a)))
        .enumerate()
    {
        out[n] = (insns[k].offset, op(d, src));
    }
    Some(out)
}

/// Whether `i` may write VGPR `r` (by encoding; memory loads counted as
/// writing four registers, so that a doubt never makes a match).
fn writes_vgpr(i: &gfx10::Instruction, r: u32) -> bool {
    let Some(&w) = i.words.first() else {
        return false;
    };
    let w1 = i.words.get(1).copied().unwrap_or(0);
    let span = |base: u32, n: u32| (base..base + n).contains(&r);
    if w >> 31 == 0 {
        // VOP2, VOP1 (0x3f; v_readfirstlane writes an SGPR), VOPC (0x3e: VCC).
        return match w >> 25 {
            0x3e => false,
            0x3f => (w >> 9) & 0xff != 2 && (w >> 17) & 0xff == r,
            _ => (w >> 17) & 0xff == r,
        };
    }
    match w >> 26 {
        0x35 => (w >> 16) & 0x3ff >= 0x100 && w & 0xff == r, // VOP3 (compares write SGPRs)
        0x33 => w & 0xff == r,                               // VOP3P
        0x32 => (w >> 18) & 0xff == r,                       // VINTRP
        0x3c => span((w1 >> 8) & 0xff, ((w >> 8) & 0xf).count_ones().max(1)), // MIMG
        0x38 => span((w1 >> 8) & 0xff, 4),                   // MUBUF / MTBUF
        0x36 | 0x37 => span(w1 >> 24, 4),                    // DS, FLAT / GLOBAL
        _ => false,
    }
}

/// The gradient multiplies [`words_for`] makes into multiplies by 1.0
/// in `native`: the composite's or the grid's.
fn gradient_muls(native: &NativeProgram) -> Option<[(usize, u32); 6]> {
    find_postfx_gradient_muls(native).or_else(|| find_grid_gradient_muls(native))
}

/// Depth of field (`DARNER_NO_DOF=1`): the programs that need a pixel's
/// circle of confusion work it out inline and end with a clamp to 23 pixels,
/// `v_med3_f32 coc, x, low, 23.0`, `low` being -23.0 (`s_mov_b32 low, -23.0`
/// earlier) or, where one side only is wanted, 0. Each such clamp becomes
/// `v_mov_b32 coc, 0` and two `s_nop` (the same three dwords): everything is
/// in focus. The branches that skip the sum already give 0. Seen in
/// `PS_CopyColorAndCoC`, `PS_DownsampleColorAndCoC`, the tile
/// classifications, the `DOFAware` temporal resolves and some composites.
fn dof_clamps(native: &NativeProgram) -> Vec<(usize, u32)> {
    const MAX: u32 = 0x41b8_0000; // 23.0
    const MIN: u32 = 0xc1b8_0000; // -23.0
    const LITERAL: u32 = 0xff;
    const ZERO: u32 = 0x80; // the inline constant 0
    const NOP: u32 = 0xbf80_0000;
    if !matches!(native.stage, HwStage::Ps | HwStage::Cs) {
        return Vec::new();
    }
    let Ok(insns) = gfx10::decode(&native.code) else {
        return Vec::new();
    };
    let mut lows: Vec<u32> = Vec::new();
    let mut out = Vec::new();
    for i in &insns {
        match *i.words.as_slice() {
            // s_mov_b32 s<d>, -23.0
            [w, MIN] if w & 0xff80_ffff == 0xbe80_03ff => lows.push((w >> 16) & 0x7f),
            // v_med3_f32, no abs, clamp or output modifiers
            [w0, w1, MAX] if w0 >> 8 == 0x00d5_5700 && w1 >> 27 == 0 => {
                let (low, high) = ((w1 >> 9) & 0x1ff, (w1 >> 18) & 0x1ff);
                if high == LITERAL && (low == ZERO || lows.contains(&low)) {
                    let mov = 0x7e00_0200 | ((w0 & 0xff) << 17) | ZERO;
                    out.extend([(i.offset, mov), (i.offset + 4, NOP), (i.offset + 8, NOP)]);
                }
            }
            _ => {}
        }
    }
    out
}

/// `rel` of a branch of one word whose top half is `op`, forward and not to the next instruction.
fn forward(branch: &gfx10::Instruction, op: u32) -> Option<u32> {
    let &[word] = branch.words.as_slice() else {
        return None;
    };
    let rel = word & 0xffff;
    (word >> 16 == op && (1..0x8000).contains(&rel)).then_some(rel)
}

/// Heat haze in `PS_EarlyComposite_HeatHaze_*` (the simple and the double one, and their
/// downsampled forms): each tests the haze's constants, at 0x118 of its buffer, puts the pixel's
/// own place in the registers it exports, and with `s_cbranch_vccnz` skips the eight samples of
/// noise that move it. The branch made `s_branch` is the program's own way for no haze: the
/// place goes out unmoved, and the rest of the composite is as it was. The branch's byte offset.
fn early_composite_heat_haze(native: &NativeProgram) -> Option<(usize, u32)> {
    const SHAPE: [&str; 11] = [
        "s_buffer_load_dwordx2",
        "s_waitcnt",
        "s_or_b32",
        "s_cmp_lg_u32",
        "s_cselect_b32",
        "v_mov_b32",
        "v_cmp_eq_u32",
        "v_mov_b32",
        "v_mov_b32",
        "s_andn2_b64",
        "s_cbranch_vccnz",
    ];
    if native.stage != HwStage::Ps {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    insns.windows(SHAPE.len()).find_map(|w| {
        if !w.iter().zip(SHAPE).all(|(i, name)| i.name() == Some(name)) {
            return None;
        }
        let Fields::Smem {
            data: Some(Operand::Scalar { dwords: 2, .. }),
            offset: 0x118,
            ..
        } = w[0].fields(native.wave64)
        else {
            return None;
        };
        let branch = &w[SHAPE.len() - 1];
        Some((branch.offset, 0xbf82_0000 | forward(branch, 0xbf87)?))
    })
}

/// Heat haze in `CS_ApplyDiffusionInScattering_HeatHaze` and its `Indirect` form: the lanes
/// without haze take a short branch that makes its factor 0, the others the long one with the
/// six samples of noise (it compares the haze's amplitude with 1e-5), and all go on to the
/// scattering. The mask made whole ahead of the short branch puts every lane in it: `s_and_saveexec_b64
/// s[d:d+1], vcc` becomes `s_mov_b64 s[d:d+1], exec`, and `v_cmpx_eq_u32 0, v` (the mask saved
/// before it) `s_nop`. The guard's byte offset.
fn scattering_heat_haze(native: &NativeProgram) -> Option<(usize, u32)> {
    const AMPLITUDE: u32 = 0x3727_c5ac; // 1e-5
    const NOP: u32 = 0xbf80_0000;
    if native.stage != HwStage::Cs {
        return None;
    }
    let insns = gfx10::decode(&native.code).ok()?;
    if !insns
        .iter()
        .any(|i| i.name() == Some("v_cmpx_lt_f32") && matches!(i.words.as_slice(), [_, AMPLITUDE]))
    {
        return None;
    }
    insns.windows(6).find_map(|w| {
        let [guard, skip_short, zero, wait, flip, skip_long] = w else {
            return None;
        };
        // (the short branch: `v_mov_b32 v, 0` and a wait)
        if skip_short.words.as_slice() != [0xbf88_0002]
            || !matches!(zero.words.as_slice(), &[z] if z & 0xfe01_ffff == 0x7e00_0280)
            || wait.name() != Some("s_waitcnt")
            || flip.name() != Some("s_andn2_b64")
            || forward(skip_long, 0xbf88)? < 0x100
        {
            return None;
        }
        let &[g] = guard.words.as_slice() else {
            return None;
        };
        match guard.name() {
            Some("s_and_saveexec_b64") if g & 0xff80_ffff == 0xbe80_246a => {
                Some((guard.offset, 0xbe80_047e | (g & 0x007f_0000)))
            }
            Some("v_cmpx_eq_u32") if g & 0xfffe_00ff == 0x7da4_0080 => Some((guard.offset, NOP)),
            _ => None,
        }
    })
}

/// Every word `strips` changes in `native`: byte offset and replacement.
/// All are found in the program as it was.
fn patches(native: &NativeProgram, strips: Strips) -> Vec<(usize, u32)> {
    let mut out = Vec::new();
    if strips.vignette {
        out.extend(vignette_branch(native));
    }
    if strips.overlay {
        out.extend(find_postfx_overlay_branch(native));
    }
    if strips.gradient {
        out.extend(gradient_muls(native).into_iter().flatten());
    }
    if strips.dof {
        out.extend(dof_clamps(native));
    }
    if strips.heat_haze {
        out.extend(early_composite_heat_haze(native).or_else(|| scattering_heat_haze(native)));
    }
    out
}

/// The words the switches that are on change in `native`, the program of `container`
/// ([`NativeProgram::postfx`]): none unless the container is one the effects are in.
pub(super) fn words_for(container: &[u8], native: &NativeProgram) -> Vec<(usize, u32)> {
    patches(native, strips_for(container, asked()))
}

/// Which of `asked` may change something in the program of `container`, by its name: the
/// composite's, for the gradient also the local-exposure grid's compute program that carries a
/// copy of it, for depth of field the programs that work out a circle of confusion, for heat haze
/// those named after it. (Cheap tests: this is asked of every program while a switch is on.)
fn strips_for(container: &[u8], asked: Strips) -> Strips {
    const GRID: &[u8] = b"ComputeLuminanceBilateralGrid";
    const DOF: [&[u8]; 5] = [
        b"CoC",
        b"DOF",
        b"Composite",
        b"TileDownsample",
        b"Downsample8x8",
    ];
    if !asked.any() {
        return Strips::default();
    }
    let named = |n: &[u8]| container.windows(n.len()).any(|w| w == n);
    let composite = container.len() <= 16_384 && named(b"Composite");
    let grid = container.len() <= 65_536 && named(GRID);
    Strips {
        vignette: asked.vignette && composite,
        overlay: asked.overlay && composite,
        gradient: asked.gradient && (composite || grid),
        dof: asked.dof && container.len() <= 16_384 && DOF.iter().any(|n| named(n)),
        heat_haze: asked.heat_haze && container.len() <= 16_384 && named(b"HeatHaze"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Hand-written programs of the shapes looked for.
    const ENDPGM: u32 = 0xbf81_0000;
    const NOP: u32 = 0xbf80_0000;
    const WAIT: u32 = 0xbf8c_0000;
    const SCC1: u32 = 0xbf85_0000;
    const NONE: Strips = Strips {
        vignette: false,
        overlay: false,
        gradient: false,
        dof: false,
        heat_haze: false,
    };
    const VIGNETTE: Strips = Strips {
        vignette: true,
        ..NONE
    };
    const OVERLAY: Strips = Strips {
        overlay: true,
        ..NONE
    };
    const GRADIENT: Strips = Strips {
        gradient: true,
        ..NONE
    };
    const DOF: Strips = Strips { dof: true, ..NONE };
    const HEAT_HAZE: Strips = Strips {
        heat_haze: true,
        ..NONE
    };
    const ALL: Strips = Strips {
        vignette: true,
        overlay: true,
        gradient: true,
        dof: true,
        heat_haze: true,
    };

    #[test]
    fn the_circle_of_confusion_clamps_become_zero() {
        // `s_mov_b32 s8, -23.0` ; `v_med3_f32 v1, v2, s8, 23.0` ;
        // `v_med3_f32 v7, v7, 0, 23.0` ; one from s9, which holds no -23.0.
        let words = [
            0xbe88_03ff,
            0xc1b8_0000,
            0xd557_0001,
            0x03fc_1102,
            0x41b8_0000,
            0xd557_0007,
            0x03fd_0107,
            0x41b8_0000,
            0xd557_0002,
            0x03fc_1302,
            0x41b8_0000,
            ENDPGM,
        ];
        let mut p = program(HwStage::Ps, &words);
        let found = patches(&p, DOF);
        assert_eq!(
            found,
            [
                (8, 0x7e02_0280),
                (12, NOP),
                (16, NOP),
                (20, 0x7e0e_0280),
                (24, NOP),
                (28, NOP)
            ]
        );
        assert!(patches(&p, VIGNETTE).is_empty());
        apply(&mut p, DOF);
        assert_eq!(names(&p, &[found[0], found[3]]), ["v_mov_b32"; 2]);
    }

    fn program(stage: HwStage, words: &[u32]) -> NativeProgram {
        NativeProgram {
            stage,
            wave64: true,
            vgprs: 64,
            layout: Vec::new(),
            used: Vec::new(),
            io: Default::default(),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
            postfx: Vec::new(),
        }
    }

    /// `p` as [`NativeProgram::patched_code`] gives it with `strips` asked of a program
    /// [`strips_for`] lets through.
    fn apply(p: &mut NativeProgram, strips: Strips) {
        p.postfx = patches(p, strips);
        p.code = p.patched_code();
        p.postfx.clear();
    }

    /// `s_buffer_load_dwordx4` (op 10) or `x16` (op 12) into `s[sdata..]`.
    fn load(op: u32, sdata: u32, offset: u32) -> [u32; 2] {
        [0xf400_0000 | op << 18 | sdata << 6, 0xfa00_0000 | offset]
    }

    /// A guard: the load, the wait, `s_cmp_eq_u32 s11, 0`, a branch of
    /// `skip` dwords, and room for it to land in.
    fn guarded(offset: u32, skip: u32) -> NativeProgram {
        let mut words = load(10, 8, offset).to_vec();
        words.extend([WAIT, 0xbf06_800b, SCC1 | skip]);
        words.resize(words.len() + skip as usize, NOP);
        words.push(ENDPGM);
        program(HwStage::Ps, &words)
    }

    /// One-word VOP2 with a VGPR `src0`: `v_mul_legacy_f32` 7, `v_fmac_f32` 43.
    fn vop2(op: u32, vdst: u32, src0: u32, vsrc1: u32) -> u32 {
        op << 25 | vdst << 17 | vsrc1 << 9 | (256 + src0)
    }

    /// The composite's gradient: lerps on v5 into v10..13 and on v4 into
    /// v13..16, the colour v0..3 multiplied by both.
    fn composite() -> NativeProgram {
        let mut words = load(12, 16, 0x290).to_vec();
        words.extend(load(12, 32, 0x2d0));
        words.push(WAIT);
        for c in 0..3 {
            words.push(vop2(43, 10 + c, 20, 5));
            words.push(vop2(43, 13 + c, 21, 4));
        }
        for c in 0..3 {
            words.push(vop2(7, 30 + c, 10 + c, c));
            words.push(vop2(7, 33 + c, 30 + c, 13 + c));
        }
        words.extend([SCC1, ENDPGM]);
        program(HwStage::Ps, &words)
    }

    /// The grid's copy: the colour sampled into v0..3 (`image_sample`),
    /// lerps on v40 and v41.
    fn grid() -> NativeProgram {
        let mut words = vec![0xf080_0708, 0x0000_0008, WAIT];
        for c in 0..3 {
            words.push(vop2(43, 10 + c, 20, 40));
            words.push(vop2(43, 13 + c, 21, 41));
        }
        for c in 0..3 {
            words.push(vop2(7, 30 + c, 10 + c, c));
            words.push(vop2(7, 33 + c, 30 + c, 13 + c));
        }
        words.push(ENDPGM);
        program(HwStage::Cs, &words)
    }

    fn names(p: &NativeProgram, at: &[(usize, u32)]) -> Vec<&'static str> {
        let insns = gfx10::decode(&p.code).unwrap();
        at.iter()
            .map(|&(a, _)| {
                insns
                    .iter()
                    .find(|i| i.offset == a)
                    .unwrap()
                    .name()
                    .unwrap()
            })
            .collect()
    }

    #[test]
    fn the_vignette_guard_becomes_a_branch_only_when_asked() {
        let mut p = guarded(544, 83);
        let original = p.code.clone();
        apply(&mut p, Strips::default());
        apply(&mut p, OVERLAY);
        assert_eq!(p.code, original);
        apply(&mut p, VIGNETTE);
        assert_eq!(p.code[16..20], ALWAYS.to_le_bytes());
        assert_eq!(p.code[..16], original[..16]);
        assert_eq!(p.code[20..], original[20..]);
        assert_eq!(gfx10::decode(&p.code).unwrap()[3].name(), Some("s_branch"));
        assert!(patches(&guarded(540, 83), VIGNETTE).is_empty());
    }

    #[test]
    fn the_overlay_blend_is_branched_over() {
        let p = guarded(1152, 7);
        assert_eq!(patches(&p, OVERLAY), [(16, 0xbf82_0007)]);
        assert!(patches(&p, VIGNETTE).is_empty());
        assert!(patches(&guarded(1156, 7), OVERLAY).is_empty());
    }

    #[test]
    fn the_gradient_multiplies_become_multiplies_by_one() {
        for mut p in [composite(), grid()] {
            let found = patches(&p, GRADIENT);
            assert_eq!(found.len(), 6);
            assert_eq!(names(&p, &found), ["v_mul_legacy_f32"; 6]);
            // src0 is the inline 1.0, vsrc1 what was multiplied.
            assert!(found.iter().all(|&(_, w)| w & 0x1ff == 0xf2));
            let sources: Vec<u32> = found.iter().map(|&(_, w)| (w >> 9) & 0xff).collect();
            assert_eq!(sources, [0, 1, 2, 30, 31, 32]);
            apply(&mut p, GRADIENT);
            assert_eq!(names(&p, &found), ["v_mul_legacy_f32"; 6]);
        }
    }

    #[test]
    fn a_gradient_short_of_three_channels_is_left_alone() {
        let mut p = grid();
        // The last multiply becomes `s_nop`.
        let last = p.code.len() - 8;
        p.code[last..last + 4].copy_from_slice(&NOP.to_le_bytes());
        assert!(patches(&p, GRADIENT).is_empty());
    }

    /// Instructions of the shapes the haze's programs have, the branch of each landing in room
    /// made for it.
    fn hazed(stage: HwStage, head: &[u32], skip: usize) -> NativeProgram {
        let mut words = head.to_vec();
        words.resize(words.len() + skip, NOP);
        words.push(ENDPGM);
        program(stage, &words)
    }

    #[test]
    fn the_early_composite_goes_the_way_of_no_haze() {
        let head = |offset: u32| {
            [
                0xf424_0016,
                0xfa00_0000 | offset, // s_buffer_load_dwordx2 s[0:1], s[44:47], offset
                WAIT,
                0x8800_0100, // s_or_b32 s0, s0, s1
                0xbf07_8000, // s_cmp_lg_u32 s0, 0
                0x8500_80c1, // s_cselect_b32 s0, -1, 0
                0x7e0a_0200, // v_mov_b32 v5, s0
                0x7d84_0ac1, // v_cmp_eq_u32 vcc, -1, v5
                0x7e0a_0302, // v_mov_b32 v5, v2
                0x7e0e_0300, // v_mov_b32 v7, v0
                0x8aea_6a7e, // s_andn2_b64 vcc, exec, vcc
                0xbf87_012a, // s_cbranch_vccnz +0x12a
            ]
        };
        let mut p = hazed(HwStage::Ps, &head(0x118), 0x12a);
        let without = Strips {
            heat_haze: false,
            ..ALL
        };
        assert!(patches(&p, without).is_empty());
        let found = patches(&p, HEAT_HAZE);
        assert_eq!(found, [(44, 0xbf82_012a)]);
        apply(&mut p, HEAT_HAZE);
        assert_eq!(names(&p, &found), ["s_branch"]);
        assert!(patches(&hazed(HwStage::Ps, &head(0x120), 0x12a), HEAT_HAZE).is_empty());
    }

    #[test]
    fn every_lane_of_the_scattering_takes_the_branch_without_haze() {
        let tail = |amplitude: u32| {
            [
                0xbf88_0002, // s_cbranch_execz +2
                0x7e12_0280, // v_mov_b32 v9, 0
                0xbf8c_3f70, // s_waitcnt vmcnt(0)
                0x8afe_7e4a, // s_andn2_b64 exec, s[74:75], exec
                0xbf88_015e, // s_cbranch_execz +0x15e
                0x7c22_24ff,
                amplitude, // v_cmpx_lt_f32 1e-5, v18
            ]
        };
        for (guard, made, name) in [
            // s_and_saveexec_b64 s[74:75], vcc
            (0xbeca_246a, 0xbeca_047e, "s_mov_b64"),
            // v_cmpx_eq_u32 0, v8
            (0x7da4_1080, NOP, "s_nop"),
        ] {
            let with = |amplitude: u32| {
                let mut words = vec![guard];
                words.extend(tail(amplitude));
                hazed(HwStage::Cs, &words, 0x15e)
            };
            let mut p = with(0x3727_c5ac);
            let found = patches(&p, HEAT_HAZE);
            assert_eq!(found, [(0, made)]);
            apply(&mut p, HEAT_HAZE);
            assert_eq!(names(&p, &found), [name]);
            assert!(patches(&with(0x3f80_0000), HEAT_HAZE).is_empty());
        }
    }

    #[test]
    fn only_the_named_programs_are_looked_at() {
        assert_eq!(strips_for(b"PS_Composite_97148495_Wrapped", NONE), NONE);
        assert_eq!(
            strips_for(b"PS_Composite_97148495_Wrapped", ALL),
            Strips {
                heat_haze: false,
                ..ALL
            }
        );
        assert_eq!(
            strips_for(b"CS_ComputeLuminanceBilateralGrid_fd055897", ALL),
            GRADIENT
        );
        assert_eq!(strips_for(b"PS_CopyColorAndCoC", ALL), DOF);
        assert_eq!(
            strips_for(b"CS_ApplyDiffusionInScattering_HeatHaze", ALL),
            HEAT_HAZE
        );
        assert_eq!(strips_for(b"PS_Water", ALL), NONE);
    }
}
