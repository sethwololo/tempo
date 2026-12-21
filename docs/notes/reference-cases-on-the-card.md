# The reference cases on the card

The cases of the reference interpreter's harness (`crates/tempo-shader/src/harness/instructions.rs`:
an instruction, the registers it starts from, the result its model gives) are run through this
tree's translation on a D3D12 card by `crates/tempo-shader/src/emit/reference_tests.rs`. This note
holds how they run, what they found and which of it reaches the title. Everything here is measured
on one machine (RTX 4090, driver 621.47, Windows 11), 2026-12-20; the models are PengVIn's, which
gives them as checked against RDNA cards (CREDITS.md).

## How a case runs

A case's program is wrapped in console instructions: a preamble moves the case's start values from
root constants into its registers, an epilogue stores the registers it ends in to a buffer. The
whole is a one-thread console compute program and takes the path a title's program takes
(`ir::build` to `emit::emit`, validated, a host pipeline).

- A lane of the case is a dispatch: 64 for a case with per-lane values, one for a case of scalars.
  Nothing runs a wave of several lanes, so cross-lane code (ballots, permutes, wave-wide branches)
  is not checked by this.
- VCC of a per-lane case is made by a comparison in the preamble and read back as the lane's bit.
  A number moved into VCC and then used as a lane mask (`v_cndmask_b32`) is not a form the
  translation takes in a compute program: it is refused ("a cross-lane operation the lane analysis
  did not find", `emit/lower/waves.rs`; an assertion until 2026-12-20, which a release build did
  not hold). No program of the title does it: all 26,148 translate as before.
- EXEC after a `v_cmpx` is told by which lanes stored: a lane left out of EXEC stores nothing.
- SCC is read by `s_cselect_b32`. The translation gives no SCC for the overflow of `s_add_i32`,
  `s_sub_i32` and `s_addk_i32` (the title never reads it): those cases run without the read, their
  value is the card's and their SCC the interpreter's.
- Fast float math is off, as in every test of the crate (`emit::shader_opt`); the other passes
  are on.

## What agrees

| battery | instructions or forms | cases | left their reference or not run |
|---|---|---|---|
| models | 327 | 532,846 | 20 |
| modifiers (neg, abs, clamp, omod, f16 sources) | 582 | 1,172,160 | 36 |
| SDWA | 1,165 | 1,493,504 | 163 |
| inline constants of `v_fma_mix*` | 3 | 576 | 3 |
| inline constants of packed halves | 20 | 10,496 | 2 |
| halves to integers | 4 | 768 | 0 |

All of it (3,210,350 cases, 3.66 million dispatches) runs in 48 s; the models alone in 8 s. Every
integer and bit instruction that is translated, every comparison, every conversion to and from
integers, the carries, the selects, and the float arithmetic outside the rows below give the
model's bits. The first measurement (before the corrections of the next section) had 29, 167 and
179 in the first three rows.

## What exact arithmetic was made to follow

Found by the first measurement and corrected the same day; each is the console's rule as its model
gives it (`gfx10/exec/valu.rs`, `gfx10/exec/num.rs`). They act where fast float math is off (the
"exact" value of the shader arithmetic row, and every test); with it on the translation is as it
was, but for the last row.

| instruction | the console's rule | before |
|---|---|---|
| omod on an f32 result (80 forms) | a NaN is left as it is; a denormal result is flushed and any zero is +0 before the scaling | a plain product: -0 stayed -0, a denormal doubled |
| `v_cvt_f32_f16` | a NaN keeps its sign and its payload (shifted left by 13) | any NaN widened to 0x7fffffff |
| `v_cubema_f32` | a major axis of zero gives +0 | the sign of the zero |
| `v_fma_mixlo_f16`, `v_fma_mixhi_f16` | the exact `a * b + c` is rounded once, to the half | rounded twice (to f32, then to the half): a last place, and an infinity just inside the largest half |
| `v_add_f16`, `v_sub_f16`, `v_subrev_f16` with MODE's rounding toward zero | the exact sum is rounded once, toward zero | the f32 sum to nearest, then toward zero |
| `v_fmaak_f32` with a literal of +0 (or a positive denormal, which is zero) | `a * b + 0`: +0 where a factor is zero | the host's compiler folds it to `a * b`, -0 where the product is |
| omod on a 16-bit result (59 forms, ten instructions) | ignored | the half was scaled (with fast float math too; no program of the title holds one) |

The single rounding of a half from an f32 sum or a multiply-add is made by rounding the f32 result
to odd with the operation's error (the error of a sum by its two-sum, of a product by a
multiply-add of the product's negative), which a narrowing then rounds as the exact value; a
product that underflows gives the side of its sign, and a finite result past the largest f32 is
that f32 under rounding toward zero.

What it changes of the title's translation (`tempo translate --against`, before and after, 26,148
programs): with the default passes 26,147 programs give the same DXIL and one differs, the program
the table of `emit/by_hash/opt_passes.rs` holds to no pass; with exact arithmetic 15,634 differ
and all still translate. What exact arithmetic costs a frame after it was not measured.

## What still does not, and where it comes from

The models battery, by cause (the list is `KNOWN` in the test, which fails when another
instruction joins it):

- **Not translated** (12): `v_mad_u32_u16`, `v_ldexp_f32`, `v_cvt_pk_u16_u32`,
  `v_cvt_pknorm_u16_f32`, `v_cvt_pknorm_i16_f32`, `s_absdiff_i32`, `s_pack_ll/lh/hh_b32_b16`,
  `s_cmovk_i32`, `s_brev_b64`, `s_flbit_i32_b64`. No program of the title holds any of them
  (census below). `s_wqm_b32` and `s_wqm_b64` are a pixel program's and the cases are compute.
- **The plain-product pass**: `v_mul_legacy_f32` as the host's product (pass 2097152 of
  `TEMPO_SHADER_OPT`, on by default) gives a NaN for a zero times an infinity or a NaN and keeps
  the product's sign on a zero; the console gives +0. With the pass off the row follows its model.
- **A zero factor**: `v_fmamk_f32` with a literal of 0 (or a denormal, which the console reads as
  0): the host's compiler folds `a * 0 + b` to `b`, so an infinite or NaN `a` is lost. Any other
  literal agrees. Seen with every pass off, so it is the driver's. No program of the title holds
  the instruction.
- **The host's functions**: `v_log_f32` next to 1 (log2 of 0x3f7fffff: -1.18e-8 for -8.6e-8) and
  `v_sin_f32` next to a multiple of a half turn, about 1e-7 off in absolute terms.
- **NaNs and denormals**: `ds_min_f32` and `ds_max_f32` return a signalling NaN quiet where the
  console returns the other operand, and do not flush a denormal (`v_min_f32` and `v_max_f32` do
  both right). No program of the title holds them.

The other batteries add, beside the same instructions under each modifier:

- **abs or neg of a NaN source**: the host's absolute value and subtraction give a NaN of their
  own (0x7fffffff here) where the console only changes the sign bit. Seen where the bits get
  through: `v_cvt_f16_f32` (0x7fff for 0x7e00) and `v_cvt_pkrtz_f16_f32`; `v_cubema_f32` with abs
  of a NaN coordinate gives a number where the console gives a NaN.
- **SDWA forms not translated** (137): a byte select on a 16-bit operation, an SDWA destination of
  a 16-bit operation. Unused by the title.
- **`v_cvt_f32_u32` of a sign-extended SDWA source**: the translation asks for the unsigned
  conversion of the extended value, as the console does, and the card gives the signed one (with
  every pass off too). Unused by the title (it sign-extends only into `v_cvt_f32_i32`,
  `v_mul_i32_i24` and `v_subrev_nc_u32`).
- `v_fma_mix_f32` and its two halves with the inline constant 0 as a factor: the host's fold
  again, the sign of a zero. `v_pk_fma_f16` with an inline integer constant read as a half;
  `v_pk_fmac_f16` and `v_dot2_f32_f16` are not translated.

None of it is an instruction that computes another thing than the console's: what differs is the
sign of a zero, a NaN's bits, and the host's logarithm and sine. Fast float math, the player's
default on NVIDIA and Intel, already gives those up by its own description.

## Which of it the title holds

`tempo translate --mnemonics <title folder>` counts every program's instructions by name and
modifiers without translating (26,148 programs, 659 forms, 25 s). Of the rows above:

| form | programs | times |
|---|---|---|
| `v_mul_legacy_f32` (every form) | 23,732 | 5,923,702 |
| `v_add_f32 omod` | 6,894 | 28,398 |
| `v_log_f32` (every form) | 8,422 | 90,005 |
| `v_sin_f32` (every form) | 11,833 | 32,069 |
| `v_cvt_f32_f16` (every form) | 9,257 | 95,500 |
| `v_fma_mixlo_f16` (every form) | 5,811 | 32,016 |
| `v_fmaak_f32` | 4,667 | 44,713 |
| `v_cubema_f32` (every form) | 2,354 | 20,765 |
| `v_fma_mixhi_f16` (every form) | 827 | 2,093 |
| `v_add_f16`, `v_sub_f16` (every form) | 41, 28 | 847, 160 |

`s_setreg_imm32_b32` is in 15,550 programs, so MODE is written often; whether a half's sum sits
between two such writes was not looked at. `ds_min_f32`, `ds_max_f32`, `v_fmamk_f32`, omod on a
16-bit result and the untranslated instructions are in none. The census does not count literals,
so how many of the `v_fmaak_f32` have one of zero is not known.
