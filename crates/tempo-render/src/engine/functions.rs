//! The engine's functions that record its graphics commands, as a table: where each is, how it
//! begins, and what becomes of it (docs/notes/native-renderer.md, "The functions").
//!
//! The addresses and first bytes are from CoinTosser (GPL-3.0-or-later,
//! `crates/hustler-pc/src/render/hooks.rs`, `hooks_rays.rs`), for the build of the title whose
//! BLAKE3 is [`BUILD`]. Nothing here changes the title: installing them is the next step.

use Fate::*;
use Group::*;

/// The executable the table is for (BLAKE3, hex): the one of `tempo_game::hooks`.
pub const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// What a function is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Draws,
    Dispatches,
    /// Copies and clears.
    Copies,
    Queries,
    Barriers,
    /// The order of lists and queues: segments, waits, writes behind the work.
    Order,
    /// Records of views and samplers, and the tables ready for a frame.
    Views,
    /// The memory a frame's own data lies in.
    FrameMemory,
    Buffers,
    Frame,
    /// Structures for ray tracing.
    Rays,
}

/// What becomes of a function.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fate {
    /// Ours runs in its place.
    Ours,
    /// Ours runs first and ends our list; then the engine's runs, for the order between queues.
    PassedOn,
    /// The engine's runs, and we hear of it.
    Heard,
}

/// One function of the engine's.
#[derive(Clone, Copy, Debug)]
pub struct Function {
    /// Its offset in the image.
    pub rva: u32,
    /// Its first whole instructions, compared before anything is changed.
    pub entry: &'static [u8],
    pub group: Group,
    pub fate: Fate,
    pub what: &'static str,
}

const fn row(
    rva: u32,
    entry: &'static [u8],
    group: Group,
    fate: Fate,
    what: &'static str,
) -> Function {
    Function {
        rva,
        entry,
        group,
        fate,
        what,
    }
}

/// The function inside the engine's draws that binds a draw's arguments: its tables, constants and
/// root views, by the bits raised for them. It takes the context and those bits. Every draw of
/// [`FUNCTIONS`] goes through it.
///
/// Source: observed in the title's executable, 2026-12-25.
pub const DRAW_ARGUMENTS: Function = row(
    0x3_2130,
    &[
        0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53,
    ],
    Group::Draws,
    Fate::Ours,
    "a draw's arguments are bound",
);

/// The same for dispatches: between draws, and in a compute queue's context. Each takes the context
/// alone, and has the pipeline set and the barriers that wait issued too.
///
/// Source: as above.
pub const DISPATCH_ARGUMENTS: [Function; 2] = [
    row(
        0x248_C2A0,
        DRAW_ARGUMENTS.entry,
        Group::Dispatches,
        Fate::Ours,
        "a dispatch's arguments are bound",
    ),
    row(
        0x248_C6B0,
        DRAW_ARGUMENTS.entry,
        Group::Dispatches,
        Fate::Ours,
        "a compute queue's dispatch's arguments are bound",
    ),
];

/// Every one of them, by group.
pub const FUNCTIONS: &[Function] = &[
    row(
        0xB_FA70,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Draws,
        Ours,
        "vertices, instanced",
    ),
    row(
        0x27_4750,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Draws,
        Ours,
        "indices, one instance",
    ),
    row(
        0x248_CE00,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Draws,
        Ours,
        "indices, instanced",
    ),
    row(
        0x555_E640,
        &[0x41, 0x56, 0x56, 0x57, 0x53],
        Draws,
        Ours,
        "mesh groups",
    ),
    row(
        0x248_D000,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Draws,
        Ours,
        "vertices, arguments in a buffer",
    ),
    row(
        0x248_D350,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Draws,
        Ours,
        "indices, arguments in a buffer",
    ),
    row(
        0x4E3_3E10,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Draws,
        Ours,
        "mesh groups, arguments in a buffer",
    ),
    row(
        0x248_D1B0,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54],
        Draws,
        Ours,
        "vertices, arguments at an address",
    ),
    row(
        0x248_D500,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54],
        Draws,
        Ours,
        "indices, arguments at an address",
    ),
    row(
        0x555_E800,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54],
        Draws,
        Ours,
        "mesh groups, arguments at an address",
    ),
    row(
        0x5_6A20,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Dispatches,
        Ours,
        "groups, between draws",
    ),
    row(
        0x248_CA90,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Dispatches,
        Ours,
        "between draws, arguments in a buffer",
    ),
    row(
        0x248_CBE0,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Dispatches,
        Ours,
        "between draws, arguments at an address",
    ),
    row(
        0x13_E340,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54],
        Dispatches,
        Ours,
        "groups, on a compute queue",
    ),
    row(
        0x9_4360,
        &[0x41, 0x57, 0x41, 0x56, 0x56],
        Dispatches,
        Ours,
        "on a compute queue, arguments in a buffer",
    ),
    row(
        0x248_CD20,
        &[0x41, 0x56, 0x56, 0x57, 0x53],
        Dispatches,
        Ours,
        "on a compute queue, arguments at an address",
    ),
    row(
        0x4F_4210,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Copies,
        Ours,
        "one resource to another",
    ),
    row(
        0x97_9650,
        &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30],
        Copies,
        Ours,
        "a part of a texture to where the processor reads it",
    ),
    row(
        0x50A_5EB0,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Copies,
        Ours,
        "targets and depth cleared",
    ),
    row(
        0x4F5_5040,
        &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20],
        Queries,
        Ours,
        "a query begins",
    ),
    row(
        0x248_2AE0,
        &[0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x28],
        Queries,
        Ours,
        "a query ends",
    ),
    row(
        0x248_4330,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54],
        Queries,
        Ours,
        "a heap of queries is resolved",
    ),
    row(
        0x5_7130,
        &[0x56, 0x48, 0x83, 0xEC, 0x50],
        Queries,
        Ours,
        "a segment ends with queries open",
    ),
    row(
        0x5_70C0,
        &[0x56, 0x48, 0x83, 0xEC, 0x50],
        Queries,
        Ours,
        "a segment begins with queries open",
    ),
    row(
        0x156_0960,
        &[0x56, 0x48, 0x83, 0xEC, 0x30],
        Barriers,
        Ours,
        "every cache is flushed",
    ),
    row(
        0x4E3_4020,
        &[0x83, 0xB9, 0xA0, 0xB1, 0x01, 0x00, 0x00],
        Barriers,
        Ours,
        "the barriers that wait, graphics",
    ),
    row(
        0x3_20E0,
        &[0x56, 0x48, 0x83, 0xEC, 0x20],
        Barriers,
        Ours,
        "the barriers that wait, graphics, by another way in",
    ),
    row(
        0x4DA_61A0,
        &[0x83, 0xB9, 0xA0, 0xB1, 0x01, 0x00, 0x00],
        Barriers,
        Ours,
        "the barriers that wait, a compute queue",
    ),
    row(
        0x4DA_61B0,
        &[0x56, 0x48, 0x83, 0xEC, 0x20],
        Barriers,
        Ours,
        "the barriers that wait, a compute queue, by another way in",
    ),
    row(
        0x248_C140,
        &[0x56, 0x48, 0x83, 0xEC, 0x20],
        Barriers,
        Ours,
        "the shading rate, first part: nothing on a PC",
    ),
    row(
        0x248_C1B0,
        &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x38],
        Barriers,
        Ours,
        "the shading rate, second part: nothing on a PC",
    ),
    row(
        0x248_C230,
        &[0x41, 0x56, 0x56, 0x57, 0x53],
        Barriers,
        Ours,
        "a target is unpacked before it is read: nothing on a PC",
    ),
    row(
        0x247_4F80,
        &[0x41, 0x56, 0x56, 0x57, 0x53],
        Barriers,
        Ours,
        "the barriers between two segments: nothing, textures rest in the common layout",
    ),
    row(
        0x4DB_D700,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Barriers,
        Heard,
        "a texture's first use in a segment",
    ),
    row(
        0x5_7300,
        &[0x41, 0x57, 0x41, 0x56, 0x56],
        Order,
        PassedOn,
        "a segment ends",
    ),
    row(
        0x4DA_9FC0,
        &[0x56, 0x53, 0x48, 0x83, 0xEC, 0x28],
        Order,
        PassedOn,
        "the frame's last segment ends",
    ),
    row(
        0x504_03A0,
        &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x28],
        Order,
        PassedOn,
        "a list is split",
    ),
    row(
        0x6C_6630,
        &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x28],
        Order,
        PassedOn,
        "a write behind the work",
    ),
    row(
        0x4ED_4670,
        &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x28],
        Order,
        PassedOn,
        "a word written behind the work",
    ),
    row(
        0x248_4AD0,
        &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30],
        Order,
        PassedOn,
        "a wait for another queue",
    ),
    row(
        0x9_4460,
        &[0x41, 0x57, 0x41, 0x56, 0x56],
        Order,
        PassedOn,
        "a compute segment ends",
    ),
    row(
        0x4FB_3B70,
        &[0x56, 0x48, 0x83, 0xEC, 0x30],
        Order,
        PassedOn,
        "a compute context ends",
    ),
    row(
        0x7D_2150,
        &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x28],
        Order,
        PassedOn,
        "a write behind a compute queue's work",
    ),
    row(
        0x248_FFD0,
        &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30],
        Order,
        PassedOn,
        "a word written behind a compute queue's work",
    ),
    row(
        0x248_FF40,
        &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30],
        Order,
        PassedOn,
        "a compute queue waits",
    ),
    row(
        0x18_8430,
        &[0x41, 0x56, 0x56, 0x57, 0x53],
        Order,
        Heard,
        "a list is taken, graphics",
    ),
    row(
        0x247_4A90,
        &[0x41, 0x56, 0x56, 0x57, 0x53],
        Order,
        Heard,
        "a list is taken, a compute queue",
    ),
    row(
        0x4FB_0A90,
        &[
            0x48, 0x83, 0xEC, 0x48, 0x45, 0x89, 0xC1, 0x4C, 0x8D, 0x44, 0x24, 0x28,
        ],
        Order,
        Ours,
        "a thread waits for a queue",
    ),
    row(
        0x4EC_C830,
        &[0x48, 0x83, 0xEC, 0x28, 0x49, 0x89, 0xC9],
        Views,
        Heard,
        "a view's or a sampler's record is written",
    ),
    row(
        0x4FD_2B50,
        &[0x48, 0x83, 0xEC, 0x28, 0x4D, 0x85, 0xC0],
        Views,
        Heard,
        "a ready table's entry, a shader view",
    ),
    row(
        0x4FD_2C60,
        &[0x48, 0x83, 0xEC, 0x28, 0x4D, 0x85, 0xC0],
        Views,
        Heard,
        "a ready table's entry, an unordered view",
    ),
    row(
        0x4FD_2BF0,
        &[
            0x48, 0x83, 0xEC, 0x28, 0x49, 0x8D, 0x40, 0x38, 0x4D, 0x85, 0xC0,
        ],
        Views,
        Heard,
        "a ready table's entry, constants",
    ),
    row(
        0x4E3_1BB0,
        &[0x41, 0x56, 0x56, 0x57, 0x53],
        Views,
        Heard,
        "a ready table's entry, plain bytes",
    ),
    row(
        0x4FB_0580,
        &[0x48, 0x89, 0xC8, 0x48, 0x2B, 0x05, 0x5E, 0x6F, 0x63, 0x02],
        Views,
        Ours,
        "a single view's place is given back",
    ),
    row(
        0x5C5_FF00,
        &[0x41, 0x57, 0x41, 0x56, 0x56],
        FrameMemory,
        Heard,
        "the frames' memory is laid out",
    ),
    row(
        0xCC_8170,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        FrameMemory,
        Heard,
        "the frames' memory is shared out",
    ),
    row(
        0x247_AC20,
        &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20],
        FrameMemory,
        Heard,
        "the frames' memory is set up",
    ),
    row(
        0x49B0,
        &[0x41, 0x57, 0x41, 0x56, 0x56],
        FrameMemory,
        Heard,
        "a context takes a page",
    ),
    row(
        0x249_0DA0,
        &[0x48, 0x8B, 0x49, 0x08, 0xE9, 0x37, 0xE6, 0x90, 0x02],
        FrameMemory,
        Ours,
        "room for constants, graphics",
    ),
    row(
        0x249_2130,
        &[0x48, 0x8B, 0x49, 0x08, 0xE9, 0xE7, 0x02, 0x9A, 0x02],
        FrameMemory,
        Ours,
        "room for constants, a compute queue",
    ),
    row(
        0xF_9F00,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54],
        FrameMemory,
        Heard,
        "room for a material's constants",
    ),
    row(
        0x4E4_B670,
        &[0x48, 0x8D, 0x44, 0x0A, 0xFF, 0x48, 0x83, 0xE1, 0xC0],
        FrameMemory,
        Ours,
        "the processor's caches are written back",
    ),
    row(
        0x30_2810,
        &[0x48, 0xFF, 0x05, 0xE9, 0xF1, 0x58, 0x06, 0xC3],
        FrameMemory,
        Ours,
        "a frame's data is counted as done",
    ),
    row(
        0x267_8250,
        &[0x48, 0x83, 0xEC, 0x28, 0x8B, 0x15, 0xEE, 0x60, 0x13, 0x05],
        FrameMemory,
        Ours,
        "the job that shows the card a frame's data",
    ),
    row(
        0x6_DC20,
        &[0x41, 0x57, 0x41, 0x56, 0x56],
        Buffers,
        Heard,
        "a buffer is made",
    ),
    row(
        0x4E8_ABE0,
        &[0x49, 0x89, 0xC8, 0x48, 0x8B, 0x49, 0x10],
        Buffers,
        Heard,
        "a buffer or a texture is unlocked",
    ),
    row(
        0x4FA_FDB0,
        &[0x56, 0x48, 0x83, 0xEC, 0x40],
        Buffers,
        Heard,
        "a buffer is released",
    ),
    row(
        0x9B_1CC0,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Buffers,
        Heard,
        "a mesh's vertices are filled, dents",
    ),
    row(
        0xF8_33E0,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Buffers,
        Heard,
        "a mesh's vertices are filled, edits",
    ),
    row(
        0x336_1680,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Buffers,
        Heard,
        "a mesh's vertices are filled, mixes",
    ),
    row(
        0x532_F140,
        &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20],
        Buffers,
        Ours,
        "the film player has a picture",
    ),
    row(
        0x248_46D0,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Frame,
        Heard,
        "the frame ends",
    ),
    row(
        0x249_0110,
        &[0x55, 0x41, 0x57, 0x41, 0x56],
        Rays,
        Ours,
        "a structure is built",
    ),
    row(
        0x249_08F0,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Rays,
        Ours,
        "a structure is made small",
    ),
    row(
        0x249_0A20,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Rays,
        Ours,
        "a structure is unpacked",
    ),
    row(
        0xFE_4E50,
        &[0x55, 0x41, 0x57, 0x41, 0x56],
        Rays,
        Ours,
        "a structure is built, a compute queue",
    ),
    row(
        0xBD_96A0,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Rays,
        Ours,
        "a structure is made small, a compute queue",
    ),
    row(
        0xEA_6C60,
        &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
        Rays,
        Ours,
        "a structure is unpacked, a compute queue",
    ),
    row(
        0x55A_CEB0,
        &[0x8D, 0x04, 0x8D, 0x00, 0x00, 0x00, 0x00],
        Rays,
        Ours,
        "an instance's flags",
    ),
    row(
        0x7_5440,
        &[0x48, 0x83, 0xEC, 0x28, 0x84, 0xD2],
        Rays,
        Heard,
        "memory for a structure",
    ),
    row(
        0xBF_AFB0,
        &[0x56, 0x48, 0x83, 0xEC, 0x20],
        Rays,
        Heard,
        "a structure's memory is given back",
    ),
    row(
        0x5B1_A6E0,
        &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30],
        Rays,
        Heard,
        "the stretch the engine deals out for structures",
    ),
    row(
        0x29_1A00,
        &[0x55, 0x41, 0x57, 0x41, 0x56],
        Rays,
        Heard,
        "a file's structure is known",
    ),
    row(
        0xBF_AEA0,
        &[0x41, 0x57, 0x41, 0x56, 0x56],
        Rays,
        Heard,
        "a list of structures nobody uses is worked off",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The jump written over a function's beginning.
    const JUMP: usize = 5;

    #[test]
    fn no_two_places_share_a_byte() {
        let mut places: Vec<_> = FUNCTIONS
            .iter()
            .map(|f| (f.rva as usize, f.entry.len(), f.what))
            .collect();
        places.sort_unstable();
        for pair in places.windows(2) {
            let [(at, len, what), (next, _, other)] = pair else {
                unreachable!("windows of two");
            };
            assert!(at + len <= *next, "{what} and {other}");
        }
    }

    #[test]
    fn a_jump_fits_over_whole_instructions() {
        for f in FUNCTIONS {
            assert!(f.entry.len() >= JUMP, "{}: {:?}", f.what, f.entry);
        }
    }

    /// The build is one the layer knows: both tables are for the same executable.
    #[test]
    fn the_build_is_one_of_the_layers() {
        assert!(tempo_game::hooks::hooks(BUILD).is_some());
    }
}
