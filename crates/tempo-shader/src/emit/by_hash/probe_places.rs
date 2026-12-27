// The entries of `by_hash::PROBE_PLACES` (off with `TEMPO_RT_LIGHT_HISTORY=title`): data only,
// read by the code there; not part of the translator's identity (`crate::sources`): each program's
// cache key takes what applies to it (`crate::emit::rules_for`), and only with the switch on.
//
// Each frame the global illumination's screen probes stand on another pixel of their 32x32 tile.
// Its place comes from a sequence that covers the tile evenly (R2: a half plus the index times
// 0.7549 and 0.5698), but the index is a hash of the tile, the probe's slot and the frame, 0 to 63,
// so in time the places are plain chance, and the mean the history keeps of them wanders
// (`docs/notes/screen-probe-history.md`).
//
// The entries leave the frame out of the hash and add it to what comes out, 0 to 15: each probe
// starts at a place of its own and walks the sequence in order, 16 places over and over, as many
// as the history holds. The hash has four numbers in (the tile's two, the slot, the frame); the
// frame's place in it takes the hash's own multiplier where it multiplies and 0 where it is added.
// Both programs make the same hash, so both change alike.
{
// CS_ScreenProbes_ActivateProbes, the tile's first probe (and, from 0x6c0, where its neighbours'
// stand): s1 and s34 are the multiplier, s45 was the frame's number in the hash.
const ACTIVATE_PROBES: Code = Code { len: 488_960, fnv: 0xcd23_0f7c_c5d9_725e, from: 0, to: 0, every_host: true, words: &[] };
// CS_ScreenProbes_ActivateRays, the probes a tile adds: s13 is the multiplier, s67 was the frame's
// number in the hash.
const ACTIVATE_RAYS: Code = Code { len: 333_760, fnv: 0x8631_d364_a1b0_2e46, from: 0, to: 0, every_host: true, words: &[] };
&[
    Code { from: 0x00f0, to: 0x00f4, words: &[
        0x872D_8F02, // s_and_b32 s45, s2, 15 (s2 is the frame; was times s1)
    ], ..ACTIVATE_PROBES },
    Code { from: 0x0188, to: 0x018c, words: &[
        0xBF80_0000, // s_nop (was the hash's addition to s45)
    ], ..ACTIVATE_PROBES },
    Code { from: 0x01d0, to: 0x01d8, words: &[
        0xD569_0006, 0x0000_0304, // v_mul_lo_u32 v6, v4, s1 (was by s45)
    ], ..ACTIVATE_PROBES },
    Code { from: 0x0220, to: 0x0224, words: &[
        0x3A0C_0D0F, // v_xor_b32 v6, v15, v6 (was s45 added to v5; the xor was part of the next)
    ], ..ACTIVATE_PROBES },
    Code { from: 0x024c, to: 0x0254, words: &[
        0xD76D_0006, 0x00B6_1306, // v_add3_u32 v6, v6, v9, s45 (was without the frame)
    ], ..ACTIVATE_PROBES },
    Code { from: 0x0704, to: 0x070c, words: &[
        0xD569_0013, 0x0000_4510, // v_mul_lo_u32 v19, v16, s34 (was by s45)
    ], ..ACTIVATE_PROBES },
    Code { from: 0x0750, to: 0x0770, words: &[
        // (was first s45 added to v19, and v18 >> 16 in v19 for a v_xad_u32 at the end)
        0x3A26_26F9, 0x0605_0613, // v_xor_b32 v19, v19, v19 >> 16 (as it was)
        0xD569_0010, 0x0002_2710, // v_mul_lo_u32 v16, v16, v19 (as it was)
        0x3A24_24F9, 0x0605_0612, // v_xor_b32 v18, v18, v18 >> 16
        0xD76D_0010, 0x00B6_2112, // v_add3_u32 v16, v18, v16, s45
    ], ..ACTIVATE_PROBES },
    Code { from: 0x0fd4, to: 0x0fdc, words: &[
        0x8743_8F07, // s_and_b32 s67, s7, 15 (s7 is the frame; was times s8)
        0xBF80_0000, // s_nop (was the hash's addition to s67)
    ], ..ACTIVATE_RAYS },
    Code { from: 0x10a0, to: 0x10a4, words: &[
        0x930F_0D45, // s_mul_i32 s15, s69, s13 (was by s67)
    ], ..ACTIVATE_RAYS },
    Code { from: 0x10dc, to: 0x10e0, words: &[
        0x895F_460E, // s_xor_b32 s95, s14, s70 (was s67 added to s13; this stood at 0x10e8)
    ], ..ACTIVATE_RAYS },
    Code { from: 0x10e8, to: 0x10ec, words: &[
        0x815F_435F, // s_add_i32 s95, s95, s67 (the added probes' index is made from s95 too)
    ], ..ACTIVATE_RAYS },
    Code { from: 0x2_a138, to: 0x2_a13c, words: &[
        0xBF80_0000, // s_nop (was s67 added to s8)
    ], ..ACTIVATE_RAYS },
]
}
