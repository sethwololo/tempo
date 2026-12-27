//! Programs of our own that a dispatch runs in place of the title's.
//!
//! Each does what the title's program does, written anew for a PC's card from a sheet of what
//! goes in and what comes out (`docs/notes/own-shaders.md`, which has how, and what each gains).
//! Its text is in `src/hlsl/own/`, compiled by the build (`build.rs`), and it binds what the
//! translation of the title's program binds, in the form replacements are made against
//! (`tempo_shader::emit::without_promotion`, `crate::shader_replace`).
//!
//! It is a second host pipeline of the title's (`crate::pipeline::lighter`), so the translation
//! runs until it is made, wherever it cannot be used, and with `TEMPO_OWN_SHADERS=0`. A replacement
//! in the player's folder for the same program comes before it.

use tempo_shader::RootType;
use tempo_shader::emit::{HostShader, USER_GROUP_BASE};

/// A program of ours.
struct Own {
    /// The title's program it stands for: the first 8 bytes of its container's BLAKE3.
    hash: u64,
    /// The user data its text reads at fixed dwords, which the translation must have there.
    user_data: &'static [(u32, RootType)],
    /// Its DXIL for each size of the host's view heap.
    builds: [Build; 2],
}

struct Build {
    /// The view heap's null slot and the slot of the view of the whole heap the text was
    /// compiled with (`build.rs`).
    views: [u32; 2],
    code: &'static [u8],
}

macro_rules! own {
    ($name:literal) => {
        [
            Build {
                views: [999_999, 606_783],
                code: include_bytes!(concat!(
                    env!("OUT_DIR"),
                    "/hlsl/own.",
                    $name,
                    ".capped.dxil"
                )),
            },
            Build {
                views: [2_097_151, 1_703_935],
                code: include_bytes!(concat!(
                    env!("OUT_DIR"),
                    "/hlsl/own.",
                    $name,
                    ".uncapped.dxil"
                )),
            },
        ]
    };
}

static PROGRAMS: [Own; 1] = [
    // The rays of each screen tile, sorted in bins, cut into batches of 32.
    Own {
        hash: 0x2809_db6c_31de_483d,
        user_data: &[(5, RootType::Table), (6, RootType::Other(USER_GROUP_BASE))],
        builds: own!("ray_batches"),
    },
];

/// Whether they are used (read at each dispatch, so that `TEMPO_AB` can alternate it).
pub(crate) fn on() -> bool {
    tempo_switch::flag!("TEMPO_OWN_SHADERS", on)
}

/// Whether there is one for the title's program `hash`.
pub(crate) fn has(hash: u64) -> bool {
    PROGRAMS.iter().any(|p| p.hash == hash)
}

/// Ours for the title's program `hash`, with the bindings of `host`, its translation.
pub(crate) fn put(hash: u64, host: HostShader) -> Result<HostShader, String> {
    let own = PROGRAMS
        .iter()
        .find(|p| p.hash == hash)
        .ok_or("no program of ours for it")?;
    for (dword, root) in own.user_data {
        if !host
            .user_data
            .iter()
            .any(|u| u.index == *dword && u.root == *root)
        {
            return Err(format!(
                "the translation has no {root:?} at dword {dword} of its user data"
            ));
        }
    }
    let views = [
        tempo_shader::emit::view_heap_limit(),
        tempo_shader::emit::heap_view_slot(),
    ];
    let build = own
        .builds
        .iter()
        .find(|b| b.views == views)
        .ok_or_else(|| format!("no build of it for a view heap that ends at {views:?}"))?;
    crate::shader_replace::with_compute(host, build.code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempo_shader::HwStage;
    use tempo_shader::emit::{SLOT_SHIFTS, SLOT_TABLES, UserData};

    /// The interface of a translation that has what every program of ours reads.
    fn interface(own: &Own) -> HostShader {
        HostShader {
            stage: HwStage::Cs,
            dxil: Vec::new(),
            user_data: own
                .user_data
                .iter()
                .map(|&(index, root)| UserData {
                    index,
                    slot: 0,
                    root,
                    dword: 0,
                })
                .collect(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            root_srvs: vec![SLOT_TABLES, SLOT_SHIFTS],
            root_uavs: Vec::new(),
            root_indexed_views: Vec::new(),
            half_views: Vec::new(),
            half_accesses: 0,
            lds_meetings: [0; 2],
            constant_reads: Vec::new(),
            slot_views: Vec::new(),
            promoted_cbvs: Vec::new(),
            promoted_images: Vec::new(),
            promoted_uavs: Vec::new(),
            form: Default::default(),
        }
    }

    /// The slots the texts were compiled with are those of the two sizes a host's view heap has.
    #[test]
    fn the_builds_are_for_the_two_view_heaps() {
        for own in &PROGRAMS {
            assert_eq!(
                own.builds.each_ref().map(|b| b.views),
                crate::descriptor::host::null_and_heap_slots()
            );
        }
    }

    #[test]
    fn each_build_binds_what_the_translation_declares() {
        for own in &PROGRAMS {
            for build in &own.builds {
                let host = crate::shader_replace::with_compute(interface(own), build.code)
                    .expect("binds what is declared");
                assert_eq!(host.dxil.len(), build.code.len());
                let mut fewer = interface(own);
                fewer.root_srvs.pop();
                assert!(crate::shader_replace::with_compute(fewer, build.code).is_err());
            }
        }
    }

    #[test]
    fn a_program_has_one_lighter_form() {
        for own in &PROGRAMS {
            assert!(has(own.hash));
            assert!(!tempo_shader::emit::has_joined(own.hash));
            assert!(!tempo_shader::emit::has_rr_variant(own.hash));
        }
    }

    #[test]
    fn a_translation_with_other_user_data_is_refused() {
        let mut host = interface(&PROGRAMS[0]);
        host.user_data[0].index += 1;
        let why = put(PROGRAMS[0].hash, host).expect_err("refused");
        assert!(why.contains("user data"), "{why}");
    }
}
