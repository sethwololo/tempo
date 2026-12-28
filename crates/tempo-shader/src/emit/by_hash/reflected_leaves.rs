// The entries of `by_hash::REFLECTED_LEAVES` (off with `TEMPO_RT_REFLECTION_LEAVES=title`): data
// only, read by the code there; not part of the translator's identity (`crate::sources`): each
// program's cache key takes what applies to it (`crate::emit::rules_for`), and only with the switch
// on.
//
// The programs that trace the reflections, by their hash's first digits. Where a ray meets a
// triangle that is not opaque they read the leaf's texture, with two limits, and past either the
// whole triangle is the hit: trees stand in water and glass as solid cards
// (`docs/notes/reflected-leaves.md`). Each walk of a program has both:
//
// - a count of the leaves the ray has gone through, against the most it may (0 where the
//   ray-tracing tier has the test off, a few otherwise). The compare becomes one of that number
//   with 0, so the ray goes on through all of them, and where the test is off it stays off;
// - bit 23 of the instance's ID, which the title sets on the near ones. The compare that ends the
//   lanes without it, or the branch taken without it, goes.
{
const ANY_COUNT_V19: &[u32] = &[
    0x7DAA_2680, // v_cmpx_ne_u32 0, v19 (was v_cmpx_lt_u32 the count, v19)
];
const ANY_COUNT_V22: &[u32] = &[
    0x7DAA_2C80, // v_cmpx_ne_u32 0, v22 (was v_cmpx_lt_u32 the count, v22)
];
const ANY_INSTANCE: &[u32] = &[
    0xBF80_0000, // s_nop (was v_cmpx_eq_u32 1, the bit; or s_cbranch_vccnz on the bit being 0)
];
const T_6D7F: Code = Code { len: 57_152, fnv: 0x819b_5549_368a_f520, from: 0, to: 0, every_host: true, words: ANY_INSTANCE };
const T_41D9: Code = Code { len: 30_464, fnv: 0xc46a_e4d2_728f_03c6, from: 0, to: 0, every_host: true, words: ANY_INSTANCE };
const T_08E5: Code = Code { len: 34_048, fnv: 0x1e77_5929_6a0c_3ea4, from: 0, to: 0, every_host: true, words: ANY_INSTANCE };
const T_0FA0: Code = Code { len: 34_240, fnv: 0xb45b_79d0_6f09_7bca, from: 0, to: 0, every_host: true, words: ANY_INSTANCE };
const T_381E: Code = Code { len: 65_472, fnv: 0xb1ff_1c27_7dc8_54c6, from: 0, to: 0, every_host: true, words: ANY_INSTANCE };
const T_8E5D: Code = Code { len: 65_216, fnv: 0x4c04_45ee_d773_4714, from: 0, to: 0, every_host: true, words: ANY_INSTANCE };
&[
    Code { from: 0x1398, to: 0x139c, words: ANY_COUNT_V19, ..T_6D7F },
    Code { from: 0x13cc, to: 0x13d0, ..T_6D7F },
    Code { from: 0x2e58, to: 0x2e5c, words: ANY_COUNT_V19, ..T_6D7F },
    Code { from: 0x2e8c, to: 0x2e90, ..T_6D7F },
    Code { from: 0x6aa8, to: 0x6aac, words: ANY_COUNT_V19, ..T_6D7F },
    Code { from: 0x6adc, to: 0x6ae0, ..T_6D7F },
    Code { from: 0x1468, to: 0x146c, words: ANY_COUNT_V22, ..T_41D9 },
    Code { from: 0x149c, to: 0x14a0, ..T_41D9 },
    Code { from: 0x15e8, to: 0x15ec, words: ANY_COUNT_V22, ..T_08E5 },
    Code { from: 0x1620, to: 0x1624, ..T_08E5 },
    Code { from: 0x16c0, to: 0x16c4, words: ANY_COUNT_V22, ..T_0FA0 },
    Code { from: 0x16f8, to: 0x16fc, ..T_0FA0 },
    Code { from: 0x15c0, to: 0x15c4, words: ANY_COUNT_V19, ..T_381E },
    Code { from: 0x15f8, to: 0x15fc, ..T_381E },
    Code { from: 0x4bd0, to: 0x4bd4, words: ANY_COUNT_V19, ..T_381E },
    Code { from: 0x4c08, to: 0x4c0c, ..T_381E },
    Code { from: 0x6228, to: 0x622c, words: ANY_COUNT_V19, ..T_381E },
    Code { from: 0x6260, to: 0x6264, ..T_381E },
    Code { from: 0x14d8, to: 0x14dc, words: ANY_COUNT_V19, ..T_8E5D },
    Code { from: 0x1510, to: 0x1514, ..T_8E5D },
    Code { from: 0x4ad8, to: 0x4adc, words: ANY_COUNT_V19, ..T_8E5D },
    Code { from: 0x4b10, to: 0x4b14, ..T_8E5D },
    Code { from: 0x6130, to: 0x6134, words: ANY_COUNT_V19, ..T_8E5D },
    Code { from: 0x6168, to: 0x616c, ..T_8E5D },
]
}
