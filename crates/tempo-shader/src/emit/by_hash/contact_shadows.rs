// The entries of `by_hash::CONTACT_SHADOWS` (off with `TEMPO_CONTACT_SHADOWS=title`): data only,
// read by the code there; not part of the translator's identity (`crate::sources`): the program's
// cache key takes what applies to it (`crate::emit::rules_for`), and only with the switch on.
//
// The programs that write the lamps' shadow mask march the depth image from each pixel toward the
// lamp, for the short shadows a shadow map misses. The march starts off the surface, pushed along
// its normal by 4 mm (byte 0x104 of its constants) times a half to one, drawn anew each frame. Where a
// pixel covers more than that the surface stands in its own way: far walls get dark dashes that
// jump every frame (`docs/notes/contact-shadow-start.md`).
//
// Each entry makes the push the larger of the title's and of two pixels at the point's distance
// (v10): 2 pixels x 2 tan(half the view's height, byte 4) x v10 / the image's height (its inverse at
// byte 0x50), before the same draw (v43). s20 and s21 hold nothing there: the next to touch them
// writes them.
{
const PUSHED_BY_TWO_PIXELS: &[u32] = &[
    0xF420_0508, 0xFA00_0004, // s_buffer_load_dword s20, s[16:19], 0x004
    0xF420_0548, 0xFA00_0050, // s_buffer_load_dword s21, s[16:19], 0x050
    0xF420_0408, 0xFA00_0104, // s_buffer_load_dword s16, s[16:19], 0x104 (the title's)
    0xBF8C_C07F, // s_waitcnt lgkmcnt(0) (the title's)
    0x0E5C_1414, // v_mul_legacy_f32 v46, s20, v10
    0x0E5C_5C15, // v_mul_legacy_f32 v46, s21, v46
    0x0E5C_5CF6, // v_mul_legacy_f32 v46, 4.0, v46
    0x205C_5C10, // v_max_f32 v46, s16, v46
    0x0E5C_5D2B, // v_mul_legacy_f32 v46, v43, v46 (was of s16 and v43)
];
&[
    // CS_GenerateShadowMasks_Checkerboard_NoHair, 5cf00dc39042edaf
    Code { len: 35712, fnv: 0xb6e6_48d7_6401_6f9a, from: 0x6824, to: 0x6834, every_host: true, words: PUSHED_BY_TWO_PIXELS },
    // 208e39fafbdf639d and b53dd5baea7ac7da, the same march in the same registers
    Code { len: 35648, fnv: 0x12d7_c9c6_f710_dfbd, from: 0x67f4, to: 0x6804, every_host: true, words: PUSHED_BY_TWO_PIXELS },
    Code { len: 35264, fnv: 0x2dd6_71a2_93de_3418, from: 0x6f64, to: 0x6f74, every_host: true, words: PUSHED_BY_TWO_PIXELS },
]
}
