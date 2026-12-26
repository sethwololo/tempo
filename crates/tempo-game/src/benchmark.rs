//! What the benchmark (`tempo benchmark`, `apps/tempo` `benchmark.rs`) needs of the title, by
//! build: the changes to its code that take it straight into the world, where its scripts run,
//! and the script functions the scenes are made with. Offsets are for one exact executable.
//!
//! From VIrage 0.7.3's `crates/virage/src` (`boot.rs`, `tick.rs`, `script.rs`, `natives.rs`;
//! GPL-3.0-or-later), which has the script functions' places and arguments from ScriptHook VI's
//! NativeDB (CC BY 4.0). Here they are data; what runs them is written anew.

use crate::hooks::{Function, Load};

/// The benchmark's table for one build.
#[derive(Debug, Clone, Copy)]
pub struct Benchmark {
    /// The first hex digits of the BLAKE3 of the original executable.
    pub blake3: &'static str,
    /// Written before the title runs. Two of its start-up phases wait for pages of its front end
    /// (the notices, the start screen, the profile's) and go on at once instead; the call that
    /// puts those pages up is left out; a script's fade-out of the picture returns at once, since
    /// what would fade it in again is refused ([`Benchmark::refused`]); the stage that draws the
    /// HUD is left out.
    pub changes: &'static [Load],
    /// The pointer to the function that starts a script by the hash of its name, which the title
    /// sets while it starts up, and the function it holds until then (it returns 0).
    pub start_script: usize,
    pub start_script_before: usize,
    /// The scripts of the title's opening, by the hash of their names: refused, the story's world
    /// is there without them.
    pub refused: &'static [u32],
    /// `script_call(thread, function, argc, args, ret, retc)`: runs a function of a script. After
    /// the outermost one of a thread returns, script functions can be called on it.
    pub script_call: Function,
    /// `descriptors(size, align, ring) -> address`: takes room in one of the rings the title puts
    /// its shader descriptors in. Asked before the rings are set up it stops the title, and with
    /// the start-up phases of [`Benchmark::changes`] cut short a recording thread can be there
    /// first (docs/notes/benchmark.md).
    pub descriptors: Function,
    /// A pointer the title sets last of all when it sets the rings up, 0 until then.
    pub descriptors_ready: usize,
    /// `(owner: *mut u32)`: the script that would own what is made now, 0 for none. A camera is
    /// made only where there is one, and goes when it ends.
    pub owner: usize,
    /// `(camera) -> address`: the camera of that number, 0 once the title let it go.
    pub camera: usize,
    /// The pointer to the object of the game's mode, and where in it the mode it is in and the
    /// one it was asked for are; both are one of `story` once the world is there.
    pub mode: usize,
    pub mode_now_at: usize,
    pub mode_asked_at: usize,
    pub story: &'static [u32],
    pub calls: ScriptFunctions,
}

/// The script functions the scenes use, by offset in the image. Each takes the script machine's
/// call: the arguments' and the results' cells of eight bytes. An entity is two cells, a vector
/// two (x and y in the first, z in the second), a number or a yes or no one.
#[derive(Debug, Clone, Copy)]
pub struct ScriptFunctions {
    /// `() -> entity`: the player's character.
    pub player_ped: usize,
    /// `(player) -> bool`: whether the player plays.
    pub player_is_playing: usize,
    /// `() -> player`.
    pub player_index: usize,
    /// `(player, position, heading, 0 × 6)`: the title's own teleport, which loads the world
    /// around the place first.
    pub teleport: usize,
    /// `(entity, alive) -> position`.
    pub entity_position: usize,
    /// `(entity, frozen)`.
    pub freeze_entity: usize,
    /// `(entity, visible)`.
    pub show_entity: usize,
    /// `() -> bool`: whether the picture is faded in.
    pub faded_in: usize,
    /// `() -> position` of the camera the last picture was drawn from.
    pub camera_drawn_at: usize,
    /// `(name's hash, position, rotation, field of view, active, order) -> camera`.
    pub make_camera: usize,
    /// `(camera, position, 0)`.
    pub move_camera: usize,
    /// `(camera, rotation, order, 0)`, in radians.
    pub turn_camera: usize,
    /// `(camera, active)`.
    pub use_camera: usize,
    /// `(yes, 0, 0, 1, 0, 0)`: the picture is drawn from the script's camera.
    pub draw_from_script_camera: usize,
    /// `(position, velocity)`: where the world is loaded around, in place of the player's.
    pub focus: usize,
    /// `() -> hour`.
    pub hour: usize,
    /// `(hour, minute, second, 0)`.
    pub set_time: usize,
    /// `(weather's hash, 1, 1, 0, 0.0, 0, 1)`: that weather from now on.
    pub set_weather: usize,
    /// `(level)`: how full the puddles are, 0 to 1, whatever the rain before; and `()`, by the
    /// rain again.
    pub set_puddles: usize,
    pub clear_puddles: usize,
}

const TABLES: &[Benchmark] = &[Benchmark {
    blake3: "b99f876b74d4a77f",
    changes: &[
        // `test al, al; jne` over the wait: always taken.
        Load {
            rva: 0x21B_7097,
            old: &[0x84, 0xC0, 0x75, 0x18],
            new: &[0x84, 0xC0, 0xEB, 0x18],
        },
        Load {
            rva: 0x21B_75BD,
            old: &[0x84, 0xC0, 0x75, 0x22],
            new: &[0x84, 0xC0, 0xEB, 0x22],
        },
        // The call that puts the front end's pages up.
        Load {
            rva: 0x21B_8E70,
            old: &[0xE8, 0x2B, 0x0A, 0x15, 0x00],
            new: &NO_CALL,
        },
        // The fade-out's first `push rsi`: `ret`.
        Load {
            rva: 0x3CE_15F0,
            old: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x70],
            new: &[0xC3, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x70],
        },
        // The HUD's stage.
        Load {
            rva: 0xFD_AD31,
            old: &[0xE8, 0x5A, 0xAC, 0x2D, 0x02],
            new: &NO_CALL,
        },
    ],
    start_script: 0x6C3_2278,
    start_script_before: 0x4810,
    refused: &[
        0xF024_C932,
        0xB5DD_D565,
        0x889F_3695,
        0xCBC1_4F15,
        0x71BD_9CF7,
        0x2163_727E,
    ],
    script_call: Function {
        rva: 0x3DE_1F10,
        // push r15; push r14; push r12; push rsi; push rdi; push rbp; push rbx; sub rsp, 30h
        entry: &[
            0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x30,
        ],
        rip_relative: &[],
    },
    descriptors: Function {
        rva: 0x4E3_19C0,
        // sub rsp, 28h; mov eax, edx; mov [rsp+20h], r8d
        entry: &[
            0x48, 0x83, 0xEC, 0x28, 0x89, 0xD0, 0x44, 0x89, 0x44, 0x24, 0x20,
        ],
        rip_relative: &[],
    },
    descriptors_ready: 0x77A_E3A8,
    owner: 0x4F6_1E80,
    camera: 0x585_5030,
    mode: 0xAAE_3B70,
    mode_now_at: 0x40,
    mode_asked_at: 0x48,
    story: &[0x5B5E_EFFE, 0xFF2E_93E0],
    calls: ScriptFunctions {
        player_ped: 0x450_4480,
        player_is_playing: 0x450_3310,
        player_index: 0x450_1320,
        teleport: 0x450_9330,
        entity_position: 0x3C0_9D00,
        freeze_entity: 0x3C0_8A00,
        show_entity: 0x3C1_4F80,
        faded_in: 0x3CD_48C0,
        camera_drawn_at: 0x3CD_2F10,
        make_camera: 0x3CC_FEE0,
        move_camera: 0x3CD_6540,
        turn_camera: 0x3CD_67E0,
        use_camera: 0x3CD_64A0,
        draw_from_script_camera: 0x3CD_5EE0,
        focus: 0x446_A220,
        hour: 0x3CD_0E10,
        set_time: 0x3CD_69A0,
        set_weather: 0x3E9_20D0,
        set_puddles: 0x3E9_13A0,
        clear_puddles: 0x3E8_31B0,
    },
}];

/// Five bytes that do nothing, in a call's place.
const NO_CALL: [u8; 5] = [0x0F, 0x1F, 0x44, 0x00, 0x00];

/// The table of the build with this BLAKE3 hash, if there is one.
pub fn table(blake3_hex: &str) -> Option<&'static Benchmark> {
    TABLES.iter().find(|t| {
        blake3_hex
            .get(..t.blake3.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(t.blake3))
    })
}

/// The title's hash of a name (Jenkins' one-at-a-time over the name in small letters): its
/// weathers and its kinds of camera are named by it.
pub const fn name_hash(name: &str) -> u32 {
    let bytes = name.as_bytes();
    let mut hash = 0u32;
    let mut i = 0;
    while i < bytes.len() {
        hash = hash.wrapping_add(bytes[i].to_ascii_lowercase() as u32);
        hash = hash.wrapping_add(hash << 10);
        hash ^= hash >> 6;
        i += 1;
    }
    hash = hash.wrapping_add(hash << 3);
    hash ^= hash >> 11;
    hash.wrapping_add(hash << 15)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_known_build_has_a_table_whose_changes_keep_their_length() {
        let t = table("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .expect("the build's table");
        for c in t.changes {
            assert_eq!(c.old.len(), c.new.len(), "at {:#x}", c.rva);
            assert_ne!(c.old, c.new);
        }
        assert!(table(&"0".repeat(64)).is_none());
        assert!(table("b99f").is_none());
    }

    #[test]
    fn a_name_s_hash_goes_by_its_small_letters() {
        assert_eq!(name_hash("a"), 0xCA2E_9442);
        assert_eq!(name_hash("Sunny"), name_hash("SUNNY"));
        // The three weathers VIrage asks for, by their hashes there.
        assert_eq!(name_hash("sunny"), 0x614A_1F91);
        assert_eq!(name_hash("overcast"), 0xBB89_8D2D);
        assert_eq!(name_hash("fog"), 0xD61B_DE01);
    }
}
