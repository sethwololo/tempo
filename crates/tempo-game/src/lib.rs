//! Everything specific to the title: its container formats, build
//! identities, and the hooks we place in its code (located by per-build
//! offsets or byte-pattern signatures).

pub mod benchmark;
pub mod hooks;
pub mod mips;
pub mod prompts;
pub mod settings;
pub mod sgd5;
pub mod subrender;

/// A specific build of the title executable we know how to run.
#[derive(Debug, Clone, Copy)]
pub struct KnownBuild {
    /// Our own label, e.g. "1.0.0 retail".
    pub label: &'static str,
    /// The first 16 hex digits of the BLAKE3 of the original executable.
    pub blake3: &'static str,
    /// Checked offsets for the button prompt hook.
    pub key_prompts: prompts::HookOffsets,
}

/// The Series X 1.0.2.1 executable: the build whose per-build addresses
/// the hooks have (`tempo_loader` `hooks`, [`hooks`]), and where LarpCity's
/// larp (v1.3.0) places its button prompt hook.
pub const BUILD_1_0_2_1: KnownBuild = KnownBuild {
    label: "1.0.2.1 (Series X)",
    blake3: "b99f876b74d4a77f",
    key_prompts: prompts::HookOffsets {
        movie_address_builder: prompts::PointerOffset(0x62f_3388),
        string_assign: prompts::CodeOffset(0xeb_ba60),
    },
};

/// Builds we support.
pub const KNOWN_BUILDS: &[KnownBuild] = &[BUILD_1_0_2_1];

/// Looks up a build by the BLAKE3 hash of its executable, in hex.
pub fn identify(blake3_hex: &str) -> Option<&'static KnownBuild> {
    KNOWN_BUILDS.iter().find(|b| {
        blake3_hex
            .get(..b.blake3.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(b.blake3))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_is_known_by_the_start_of_its_hash() {
        let hash = format!("{}{}", BUILD_1_0_2_1.blake3.to_uppercase(), "0".repeat(48));
        assert_eq!(identify(&hash).map(|b| b.label), Some(BUILD_1_0_2_1.label));
        assert!(identify(&"0".repeat(64)).is_none());
        assert!(identify("b99f").is_none());
    }
}
