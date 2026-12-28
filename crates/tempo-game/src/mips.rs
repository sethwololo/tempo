//! Where the title's functions that hold textures in memory are, by build: those that `apps/tempo`
//! `mips.rs` puts the layer in the place of, those it stands before and the calls it takes, each with
//! the bytes found there, and the title's own functions and globals it reads. Offsets are for one exact
//! executable. What each does is said where it is used.

use crate::hooks::Function;

#[derive(Debug, Clone, Copy)]
pub struct Mips {
    /// BLAKE3 of the original executable, hex.
    pub blake3: &'static str,

    /// The allocator of ranges that hold some levels only, `(bytes, counter) -> range`, and what gives
    /// one back, `(range, bytes, counter)`.
    pub new_range: Function,
    pub free_range: Function,
    /// The allocator of ranges with room for all levels, `(bytes) -> range`, what gives one back,
    /// `(address, bytes)`, and the same for a texture's memory field, `(texture)`.
    pub new_full_range: Function,
    pub free_full_range: Function,
    pub free_full_range_of: Function,
    /// The command that maps (2) and unmaps (5) a range's pages, `(command, address, bytes)`.
    pub map_pages: Function,
    /// Whether bytes of a range are still being read, `(address, bytes) -> bool`.
    pub being_read: Function,
    /// Whether the levels a texture is to lose can go, `(texinfo, levels) -> bool`.
    pub can_drop: Function,

    /// The call of the update of a due job, `(job) -> sequence number`.
    pub run_job: CallSite,
    /// The call that shows an entry's new levels, `(texinfo, entry)`.
    pub swap_in: CallSite,
    /// The three reads of levels, `(file, file offset, range, offset in it, bytes)`.
    pub reads: [CallSite; 3],
    /// The call that makes the resource of a loaded texture at its place, `(texture, placement) -> bool`.
    pub create_loaded: CallSite,
    /// The call that makes an item that reads texels for the one streamed texture the title reads,
    /// `(texture) -> item`.
    pub streamed_item: CallSite,
    /// The call of the reader of rows kept in a texture that finds the drawable with it,
    /// `(archetype) -> drawable`.
    pub rows_drawable: CallSite,

    /// The release of a texture's resource and memory, `(texture)`.
    pub release: Function,
    /// Where the processor reads a texture's memory, `(memory field, resource object) -> address`.
    pub address_of: Function,
    /// The maker of an item that reads a loaded texture's texels, `(texture, plane, level) -> item`.
    pub new_item: Function,

    /// The console's description of a resource for the title's of a texture,
    /// `(out, description, bound as, may be tiled)`.
    pub d3d_desc: usize,
    /// The title's name for a streamed texture, `(texinfo) -> u64`.
    pub name_hash: usize,
    /// The title's allocation of memory aligned to 16 bytes, `(bytes) -> memory`.
    pub new16: usize,

    /// The classes of streamed textures (56 bytes each, the array itself).
    pub classes: usize,
    /// A pointer to the slots of streamed textures (16 bytes each, first the texture).
    pub slots: usize,
    /// The list of jobs that wait for their frame, which is at their +0x88 (docs/notes/mip-jobs.md),
    /// and the render thread's count of frames (u32).
    pub jobs_pending: usize,
    pub render_frame: usize,
    /// The records of the files with streamed textures, pointers by a texinfo's byte +4: +0 the file's
    /// texinfos, 8 bytes each, +36 the hash of its path.
    pub files: usize,
    /// The view of the texture that stands in for a missing one.
    pub default_view: usize,
    /// The views the title's samplers on the processor use (+8 the texels' address).
    pub cpu_views: [usize; 8],
    /// The name of the one streamed texture the title reads (a constant in its code).
    pub read_hash: u64,
}

/// A direct call in title code: where it is and its five bytes.
#[derive(Debug, Clone, Copy)]
pub struct CallSite {
    pub rva: usize,
    pub bytes: [u8; 5],
}

impl CallSite {
    /// The offset in the image of the function it calls, for an `E8`.
    pub fn callee(&self) -> Option<usize> {
        let [0xE8, rel @ ..] = self.bytes else {
            return None;
        };
        (self.rva + 5).checked_add_signed(i32::from_le_bytes(rel) as isize)
    }
}

const MIPS: &[Mips] = &[Mips {
    blake3: "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",
    // push r15, r14, r12, rsi.
    new_range: Function {
        rva: 0x34_BC70,
        entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56],
        rip_relative: &[],
    },
    // push r15, r14, r12, rsi, rdi, rbx; sub rsp, 28h.
    free_range: Function {
        rva: 0x37_16A0,
        entry: &[
            0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x28,
        ],
        rip_relative: &[],
    },
    // sub rsp, 28h; call.
    new_full_range: Function {
        rva: 0x43C_4830,
        entry: &[0x48, 0x83, 0xEC, 0x28, 0xE8, 0xA7, 0x71, 0xE5, 0xFD],
        rip_relative: &[],
    },
    // add rcx, [rip+...].
    free_full_range: Function {
        rva: 0x41_DBE0,
        entry: &[0x48, 0x03, 0x0D, 0xD9, 0xFE, 0x9F, 0x09],
        rip_relative: &[],
    },
    // push rsi; sub rsp, 20h; mov rsi, rcx.
    free_full_range_of: Function {
        rva: 0x41_DB90,
        entry: &[0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xCE],
        rip_relative: &[],
    },
    // push rsi, rdi, rbx; sub rsp, 30h.
    map_pages: Function {
        rva: 0x28C_B9B0,
        entry: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30],
        rip_relative: &[],
    },
    // push r14, rsi, rdi, rbx; sub rsp, 28h.
    being_read: Function {
        rva: 0x4FD_2870,
        entry: &[0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x28],
        rip_relative: &[],
    },
    // push r15, r14, rsi, rdi, rbp, rbx.
    can_drop: Function {
        rva: 0x4FD_26E0,
        entry: &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53],
        rip_relative: &[],
    },
    run_job: CallSite {
        rva: 0x4FD_23E8,
        bytes: [0xE8, 0xF3, 0x08, 0x15, 0xFB],
    },
    swap_in: CallSite {
        rva: 0x12_2091,
        bytes: [0xE8, 0x5A, 0x2B, 0x2A, 0x04],
    },
    reads: [
        CallSite {
            rva: 0x12_2F1B,
            bytes: [0xE8, 0x90, 0x12, 0x07, 0x00],
        },
        CallSite {
            rva: 0x43C_4B41,
            bytes: [0xE8, 0x6A, 0xF6, 0xDC, 0xFB],
        },
        CallSite {
            rva: 0x43C_4BD8,
            bytes: [0xE8, 0xD3, 0xF5, 0xDC, 0xFB],
        },
    ],
    create_loaded: CallSite {
        rva: 0x32_5141,
        bytes: [0xE8, 0xCA, 0x8C, 0x61, 0x01],
    },
    streamed_item: CallSite {
        rva: 0x12_38D4,
        bytes: [0xE8, 0x87, 0x8B, 0xB8, 0x05],
    },
    rows_drawable: CallSite {
        rva: 0x404_D79F,
        bytes: [0xE8, 0x8C, 0x3B, 0xE4, 0x00],
    },
    // push rsi; sub rsp, 40h.
    release: Function {
        rva: 0x4FB_0460,
        entry: &[0x56, 0x48, 0x83, 0xEC, 0x40],
        rip_relative: &[],
    },
    // sub rsp, 28h; mov rax, rcx.
    address_of: Function {
        rva: 0x4FD_2980,
        entry: &[0x48, 0x83, 0xEC, 0x28, 0x48, 0x89, 0xC8],
        rip_relative: &[],
    },
    // push r14, rsi, rdi, rbx.
    new_item: Function {
        rva: 0x97_9750,
        entry: &[0x41, 0x56, 0x56, 0x57, 0x53],
        rip_relative: &[],
    },
    d3d_desc: 0x4EC_C7F0,
    name_hash: 0x50E_2130,
    new16: 0x4F9_7130,
    classes: 0x9C3_E1D0,
    slots: 0x9C3_E108,
    jobs_pending: 0x9C3_D808,
    render_frame: 0xA94_37AC,
    files: 0x929_CF20,
    default_view: 0x999_E9E0,
    cpu_views: [
        0x7ED_0408, 0x7EC_8948, 0x7ED_03C8, 0x7EC_EB48, 0x7ED_0428, 0x7EC_A1C8, 0x7EC_BA48,
        0x7ED_03E8,
    ],
    read_hash: 0xC4A9_C59F_29BB_24DD,
}];

/// The table of the build with this BLAKE3 hash, if we have one for it.
pub fn mips(blake3_hex: &str) -> Option<&'static Mips> {
    MIPS.iter()
        .find(|m| m.blake3.eq_ignore_ascii_case(blake3_hex))
}
