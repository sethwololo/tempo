//! A hand-made console compute program that reads through each kind of binding a translated
//! program has: what the renderer form's bindings are tested with, here (is the program made as
//! the form says) and in `tempo-render` (does it read the right bytes when bound so).

use crate::emit::{self, HostShader};
use crate::native::{
    ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource,
};
use crate::{Container, ShaderError, io, ir, resource, structure};

/// The root parameter that points at the program's table, and the table's entries.
pub const TABLE: u8 = 1;
/// A raw buffer the program writes: a dword for each read, in the order of [`Reads`].
pub const WRITTEN: u32 = 0;
/// A buffer read by scalar loads, at an offset fixed in the code and at a computed one.
pub const BUFFER: u32 = 1;
/// A constant view, likewise.
pub const CONSTANTS: u32 = 2;

/// Where the program reads, in bytes. The computed offsets are the root constants
/// (root parameter 0) dwords 0 and 1.
#[derive(Debug, Clone, Copy)]
pub struct Reads {
    pub buffer: u32,
    pub constants: u32,
}

/// `s_load_dwordx4 s[dst:dst+3], s[4:5], offset`.
fn load_descriptor(dst: u32, entry: u32) -> [u32; 2] {
    [
        0x3D << 26 | 2 << 18 | dst << 6 | 4 >> 1,
        (125 << 25) | (32 * entry),
    ]
}

/// `s_buffer_load_dword s<dst>, s[base:base+3]`, at `offset` or at the bytes in `s<register>`.
fn load_dword(dst: u32, base: u32, offset: Result<u32, u32>) -> [u32; 2] {
    let at = match offset {
        Ok(bytes) => 125 << 25 | bytes,
        Err(register) => register << 25,
    };
    [0x3D << 26 | 8 << 18 | dst << 6 | base >> 1, at]
}

/// The program: `s0..s3` root constants, `s4` the table, one thread a group. It stores what it
/// read of the buffer at the fixed offset, of the buffer at the computed one, of the constants at
/// the fixed one and of the constants at the computed one.
pub fn program(at: Reads) -> NativeProgram {
    const S_MOV_S5_0: u32 = 0xBE80_0000 | 5 << 16 | 3 << 8 | 0x80;
    const S_ENDPGM: u32 = 0xBF81_0000;
    let mut words = vec![S_MOV_S5_0];
    words.extend(load_descriptor(8, WRITTEN));
    words.extend(load_descriptor(12, BUFFER));
    words.extend(load_descriptor(16, CONSTANTS));
    words.extend(load_dword(20, 12, Ok(at.buffer)));
    words.extend(load_dword(21, 12, Err(0)));
    words.extend(load_dword(22, 16, Ok(at.constants)));
    words.extend(load_dword(23, 16, Err(1)));
    for k in 0..4u32 {
        // v_mov_b32 v<k>, s<20 + k>; buffer_store_dword v<k>, s[8:11], offset 4 k
        words.push(0x7E00_0000 | k << 17 | 1 << 9 | (20 + k));
        words.push((0x38 << 26) | (0x1C << 18) | (4 * k));
        words.push(0x80 << 24 | (8 >> 2) << 16 | k << 8);
    }
    words.push(S_ENDPGM);
    let param = |root, sgprs, user_data, slot| RootParam {
        root,
        table_offset_dwords: 0,
        sgprs,
        base_register: 0,
        user_data,
        slot,
    };
    let entry = |kind, entry: u32| UsedResource {
        kind,
        root: RootType::Table,
        table_offset_dwords: 8 * entry,
        lower_bound: entry,
        stride: 0,
        dwords: 4,
        user_data: 4,
        slot: TABLE,
    };
    NativeProgram {
        stage: HwStage::Cs,
        wave64: false,
        vgprs: 8,
        layout: vec![
            param(RootType::Constants, 4, 0, 0),
            param(RootType::Table, 1, 4, TABLE),
        ],
        used: vec![
            entry(ResourceType::Uav, WRITTEN),
            entry(ResourceType::Srv, BUFFER),
            entry(ResourceType::Cbv, CONSTANTS),
        ],
        io: StageIo::Cs(ComputeIo {
            // (five user registers: s0..s4)
            rsrc2: 5 << 1,
            threads: [1, 1, 1],
        }),
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        postfx: Vec::new(),
    }
}

/// [`emit::translate`] of a program that comes in no container.
pub fn translate(native: &NativeProgram) -> Result<HostShader, ShaderError> {
    let p = ir::build(&native.code, native.wave64, native.vgprs)?;
    let st = structure::structure(&p)?;
    let res = resource::track(&p, &native.layout, native.stage, Some(&st))?;
    let io = io::raise(&p, native)?;
    let c = Container {
        digest: [0; 16],
        version: (0, 0),
        size: 0,
        parts: Vec::new(),
        raw: &[],
    };
    emit::emit(&c, native, &p, &st, &io, &res)
}
