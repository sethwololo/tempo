//! The atlas of the lights' ray-traced shadows (`docs/notes/shadow-atlas.md`): the nine programs
//! that write or read it agree on `round(63 share) << 2 | frames`, which the lighting reads as
//! byte / 255.
//!
//! Here, not in `src/emit/by_hash.rs`, for the reason `tiled_shadows.rs` gives: that file is among
//! the translator's sources, and the data files are not.

use tempo_shader::gfx10::decode;

/// `by_hash::Code`, which is the crate's own.
#[allow(dead_code)]
struct Code {
    len: usize,
    fnv: u64,
    from: usize,
    to: usize,
    words: &'static [u32],
    every_host: bool,
}

const DEFRAG_SCAN: &[u32] = include!("../src/emit/by_hash/defrag_scan.rs");
const CODE: &[Code] = include!("../src/emit/by_hash/code.rs");

/// The programs, by their code's FNV-1a, with how many times each reads and stores the atlas.
const PROGRAMS: [(u64, &str, usize, usize); 9] = [
    (0x7d4f_6a98_8048_f8a5, "CS_TraceShadowRays_Eighth", 8, 4),
    (0x45c8_7111_6503_c504, "CS_TraceShadowRays_Quarter", 4, 4),
    (0x5690_0878_bb3a_ee8d, "CS_TraceShadowRays_Half", 2, 2),
    (0x9505_05c0_774f_7e5b, "CS_TraceShadowRays_Full", 1, 1),
    (
        0xb9d2_35c2_9630_452e,
        "CS_TraceShadowRays_FullAdaptive",
        2,
        2,
    ),
    (
        0xb4e6_f7a4_f66f_a67a,
        "CS_DenoiseShadowMaskPoissonDisc",
        9,
        2,
    ),
    (0xc068_29c0_7137_5be2, "its second build", 9, 2),
    (0x342a_9848_c7dc_1377, "ScreenSpaceOnlyCheckerboard", 0, 2),
    (0x40c3_10aa_bce1_82f4, "ScreenSpaceOnlyFullRes", 0, 1),
];

/// `words` as the instructions they hold, each whole.
fn text(words: &[u32]) -> Vec<String> {
    // (with an `s_endpgm` after it, which the decoder ends at)
    let words = words.iter().chain(&[0xBF81_0000]);
    let code: Vec<u8> = words.flat_map(|w| w.to_le_bytes()).collect();
    let insts = decode(&code).expect("whole instructions");
    let mut text: Vec<String> = insts.iter().map(|i| i.text(false)).collect();
    assert_eq!(text.pop().as_deref(), Some("s_endpgm"));
    text
}

fn entries(fnv: u64) -> Vec<&'static Code> {
    CODE.iter().filter(|c| c.fnv == fnv).collect()
}

/// Every read takes the share from the byte's upper six bits and the frames from its lower two, and
/// every store puts them there; a share is squared nowhere and its root taken nowhere, so each read
/// and each store has a move in the square's or the root's place.
#[test]
fn every_program_of_the_atlas_keeps_the_share_over_the_frames() {
    for (fnv, name, reads, stores) in PROGRAMS {
        let texts: Vec<Vec<String>> = entries(fnv).iter().map(|c| text(c.words)).collect();
        let read = |t: &Vec<String>| {
            t.len() == 2 && t[0].starts_with("v_lshrrev_b32") && t[0].contains(", 2, v")
        };
        let over = |t: &Vec<String>| t[0].starts_with("v_lshl_or_b32") && t[0].contains(", 2, v");
        let shifted = |t: &Vec<String>| t.last().unwrap().starts_with("v_lshlrev_b32 v5, 2, v5");
        let moved = |t: &Vec<String>| t.len() == 1 && t[0].starts_with("v_mov_b32");
        let count = |f: &dyn Fn(&Vec<String>) -> bool| texts.iter().filter(|t| f(t)).count();
        assert_eq!(count(&read), reads, "{name}: reads");
        assert_eq!(count(&over) + count(&shifted), stores, "{name}: stores");
        assert_eq!(count(&moved), reads + count(&over), "{name}: moves");
        for t in texts.iter().filter(|t| read(t)) {
            // `v_lshrrev_b32 value, 2, byte` before `v_and_b32 byte, 3, byte`
            let byte = t[0].rsplit(' ').next().unwrap();
            assert_eq!(t[1], format!("v_and_b32 {byte}, 3, {byte}"), "{name}");
        }
        assert!(
            !texts.iter().flatten().any(|t| t.starts_with("v_sqrt_f32")),
            "{name}: a root"
        );
    }
}

/// The filter's two builds store the mean of the nine shares they add, not their sum.
#[test]
fn the_filter_stores_a_mean() {
    for fnv in [0xb4e6_f7a4_f66f_a67a, 0xc068_29c0_7137_5be2] {
        let ninth: Vec<&Code> = entries(fnv)
            .into_iter()
            .filter(|c| c.words.len() * 4 > c.to - c.from)
            .collect();
        let [ninth] = ninth[..] else {
            panic!("one stretch goes past the program's end");
        };
        assert_eq!(text(ninth.words)[0], "v_add_f32 v5, v11, v0");
        assert_eq!(f32::from_bits(ninth.words[2]), 1.0 / 9.0);
    }
}

/// What the lighting reads, byte / 255, is within 3/255 of the share, whatever the frames.
#[test]
fn the_lighting_reads_the_share() {
    for step in 0..=1000 {
        let share = step as f32 / 1000.0;
        for frames in 0..=3u32 {
            let byte = ((63.0 * share + 0.5) as u32) << 2 | frames;
            let read = byte as f32 / 255.0;
            // (the six bits' own half step besides)
            assert!((read - share).abs() <= 3.0 / 255.0 + 0.5 / 63.0, "{share}");
        }
    }
    // full shadow with three frames behind it, as the title keeps it: three quarters lit
    assert!((f32::from(0xC0u8) / 255.0 - 0.753).abs() < 0.001);
}
