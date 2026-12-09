# Program metadata

What the body of a program's inflated block (docs/notes/shader-container.md) says about the
program besides its code: how the root signature reaches its registers, which instructions load
which descriptors, its inputs and outputs, and the registers the hardware is set up with. Observed
in the eleven containers the title binds before its first screen (kept in `local/`, never in the
repo), each field compared with what the console compiler's `dxc -dumpbin` prints for it. Words
are little-endian. A field the eleven hold the same value in is only known to be that value: the
code panics on any other.

## The body starts with a table of per-stage records; the program's own stage's record holds the rest

The body's first 8 bytes are 6, then come 8-byte offsets, one per stage slot, from the body's
start: the slot at 0x28 is a vertex program's, 0x30 a pixel program's, 0x48 a mesh program's,
0x60 a compute program's. In each of the eleven, and in each mesh program, only its own stage's
slot has an offset, 0xb0; the others, and filler words
elsewhere, are `DEADBEEF DEADBEEF`. Below, R is that record's offset and D = R + 0x54, where the
stage's own data starts. In the record:

| At | What |
|---|---|
| R + 0x00, R + 0x08 | the code's offset (from the body's start) and size, 8 bytes each |
| R + 0x14 | a flags word whose byte 0 is 0, or 4 in the four vertex programs with a vertex fetch |
| R + 0x28, R + 0x38 | the root records' 8-byte offset and 4-byte count (1 to 46) |
| R + 0x30, R + 0x3c | the used-resource records' 8-byte offset and 4-byte count (0 to 4) |
| R + 0x70 | the descriptor-load header's 8-byte offset, or `DEADBEEF DEADBEEF` in the six programs that load no descriptor |

The eleven are all wave64 (their listings: `enable_wave32: 0`); a flags byte other than those seen
panics, since it may mean another wave size.

Source: observed: the eleven bodies against their listings (the code as in
docs/notes/shader-container.md; the counts are the listing's root signature layout and used
resource counts; the programs with a descriptor-load header are those whose listing prints
descriptor loads).
Used by: `tempo_shader::metadata::{read, code}`.

## A root record says which user SGPRs carry which root parameter

Each record is five 4-byte words: a kind, an offset in dwords into a descriptor table, a number
of user SGPRs, a shader register, and a word whose byte 0 is the first user SGPR and byte 1 the
root parameter's index (or the static sampler's), its upper bytes 0. The kinds seen:

| Kind | What it is | User SGPRs | Seen |
|---|---|---|---|
| 0 | root constants | the constants, one each | `s9`, 2 SGPRs, parameter 1 |
| 1 | a root descriptor | its 64-bit address | `s[8:9]`, parameter 0 |
| 3 | a range of a descriptor table | the table's 32-bit address, shared by its ranges | `s8`, or `s4` and `s5` in the compute program |
| 4 | a static sampler | none: its register, and the sampler's index in byte 1 | 21 or 13 per program |
| 5 | the resource heap | its 32-bit address | `s13` in the smallest mesh program |
| 6 | the sampler heap | its 32-bit address | `s11` |

For example the smallest vertex program has one record, `1, 0, 2, 0, 0x8`: a root descriptor of
parameter 0 in `s8` and `s9`, which its code reads as a buffer's address. A table's ranges each
have a record giving the range's dword offset in the table (8 dwords a descriptor) and its first
register.

Kind 5 is first seen in the mesh programs, 6,545 of them, each loading its dynamic shader
resources' descriptors from that SGPR's address (see the descriptor loads below).

Source: observed: the records against the listings' root signature layouts (kind names
`ROOT_CONSTANT`, `ROOT_DESCRIPTOR_64`, `DESCRIPTOR_TABLE_RANGE`, `IMMEDIATE_SAMPLER`,
`RESOURCE_HEAP_PTR`, `SAMPLER_HEAP_PTR`), and the code reading those SGPRs.
Used by: `tempo_shader::metadata::{read, Root}`.

## A used-resource record names each resource the program uses and the root parameter it comes through

Each used-resource record is five 4-byte words: a type in byte 0 (0 SRV, 1 sampler, 2 CBV, 3 UAV) and the
kind of root record it comes through in byte 1 (as above); the offset in dwords in the
descriptor table; the first register; a stride; and a word whose byte 0 is the descriptor's size
in dwords, byte 1 the first user SGPR and byte 2 the root parameter's index (or the static
sampler's), its last byte 0. For example the smallest vertex program uses SRV `t0` through the
root descriptor of parameter 0 in `s8` and `s9`, and the pixel program that samples a texture
uses the static sampler `s14`, the root signature's static sampler 2.

Source: observed: the records against the listings' used resources (`resource_type`,
`root_type`, `table_offset_dwords`, `resource_lower_bound`, `resource_stride`,
`descriptor_reg_count`, `allocated_offset`, `orig_rootsig_slot_id`).
Used by: `tempo_shader::metadata::{read, Used}`.

## A descriptor-load record names the resource an instruction loads the descriptor of

The descriptor-load header is 8 filler bytes, the 8-byte offset of the records, their size in
bytes (16 each) and the word 7. Each record is four 4-byte words: the byte offset in the code of
an `s_load_dwordx4` or `s_load_dwordx8` whose result is a resource's descriptor; a word whose byte
0 is 1 for a load of a register's descriptor and 2 for a dynamic one (below), byte 1 the resource
class and byte 2 the resource kind; the register; and the register space. Class and kind are
DXIL's numbering: class 0 SRV, 1 UAV, 2 CBV, 3 sampler; kind 1 `Texture1D`, 2 `Texture2D`, 4
`Texture3D`, 7 `Texture2DArray`, 10 `TypedBuffer`, 11 `RawBuffer`, 12 `StructuredBuffer`, 13
`CBuffer`. Kind 1 is first seen in Bink's
compute programs, a UAV `u6` they store a 1D table to. In the eleven, nine loads in five programs,
all in space 1: for example the compute program's load at 0x94 is UAV `u6`, a `Texture3D`. Kind 7
is first seen in a pixel program after the first screen, SRV `t3` loaded at 0x38, which its code
reads with `image_load` of dimension `2D_ARRAY`.

A record whose byte 0 is 2 is a dynamic load, which the listing prints apart from the others
(`dynamic_descriptor_loads`, with no register or space): the code computes the descriptor's place,
and the record's register and space are 0. The one seen in the eleven, in the same program, is
`0xe0, 0x000e0302, 0, 0`: class 3 and kind 14 (a sampler). Its instruction is `s_load_dwordx4
s[8:11], s[10:11], s0`, from the sampler heap's address (root kind 6). A sampler's load has only
been seen dynamic.

In the eleven every other load is of space 1, so byte 0 and the last word are both 1 there; the
mesh programs tell them apart. Their 59,426 loads of a register's descriptor are of spaces 0
(24,671), 1 and 2, the last word always the listing's space and byte 0 always 1; their 14,491
dynamic loads are samplers' (4,974) and shader resources' (`Texture1D`, `Texture2D`,
`TypedBuffer`, `RawBuffer`, `StructuredBuffer`), byte 0 always 2. The smallest mesh program's
dynamic load at 0xbc is `s_load_dwordx4 s[4:7], s[4:5], s6`, a `TypedBuffer` from the resource
heap's address it read from `s13`.

Source: observed: the records against the listings' descriptor loads (`instr_offset`,
`resource_class`, `index`, `space`, `resource_kind`; `bound_descriptor_loads` and
`dynamic_descriptor_loads`), in the eleven and in all 6,685 mesh programs; public: `DXIL::ResourceClass` and
`DXIL::ResourceKind` in
https://github.com/microsoft/DirectXShaderCompiler/blob/main/include/dxc/DXIL/DxilConstants.h.
Used by: `tempo_shader::metadata::{read, Load}`.

## The hardware's program registers, per stage, give the number of user SGPRs and what follows them

The `SPI_SHADER_PGM_RSRC2` register of the program's stage is at D + 0x194 for a vertex program,
D + 0x128 for a pixel program and D + 0x24 for a compute program; its bits 1 to 5 are the number of user SGPRs
(9 to 12 in the graphics programs, 6 in the compute program). For a compute program bits 7, 8 and
9 enable the thread group's X, Y and Z ids and bits 11 and 12 count the thread-id VGPRs less one
(all three, and 2, in the eleven); its thread group size follows at D + 0x28, + 0x2c and + 0x30 (8,
8, 1).

A mesh program has no such register in its record: its number of user SGPRs is in its own
fields (next section).

At launch the user SGPRs come first, from `s0`, except in a mesh program, whose user SGPRs start
at `s8`: there the SGPR a root or used-resource record names (`s8` to `s21` in the mesh programs)
is `s8` plus that number, `s16` to `s29`. A pixel program's next SGPR holds the primitive
mask its interpolation reads through `m0`; a compute program's next three hold the group's X, Y
and Z ids, and its `v0`, `v1`, `v2` the thread's ids in the group. A vertex program's `v0` holds
the vertex's index.

Source: observed: the registers against the listings (`user_sgpr`, `tgid_x_en`...,
`tidig_comp_cnt`, `num_thread_x`...); the pixel programs moving the SGPR after their user SGPRs
into `m0` before interpolating (`s_mov_b32 m0, s12` with 12 user SGPRs), the compute program
computing its global X id as `v_lshl_add_u32 v0, s6, 3, v0` (the group's X id times its width 8,
plus `v0`) and Y likewise from `s7` and `v1`, and the smallest vertex program, whose input is
`SV_VertexID`, indexing a buffer with `v0`. Public: "RDNA 2", section 3.12.2 ("SGPR
Initialization": user data, then the pixel shader's `prim_mask`, the compute shader's
`threadgroup_id0..2`; "VGPR0 = thread ID in group, X dimension"...).
Used by: `tempo_shader::metadata::{read, StageInfo}`.

## A mesh program's fields give its thread group, its output limits and its outputs

In a mesh program's record, D + 0x448 holds the most vertices it outputs in bits 0 to 15 and the
most primitives in bits 16 to 31; D + 0x44c its thread group's size in bits 0 to 15, its number of
user SGPRs in bits 16 to 23 and its primitive type in bits 24 to 31; D + 0x450 the 8 its user
SGPRs are offset by (above). In all 6,685 mesh programs the group is 128 threads, the limits 128
and 128, the type 2 (triangles), the user SGPRs 13 to 17, each up to the last SGPR a root record
names. Its input count (at D + 0xc4, as a vertex program's) is 0.

Its outputs are records as a vertex program's (6 bytes at D + 0xc8, their count at D + 0x188):
a usage, the `OSG1` register, the export parameter, then a second `OSG1` register, 0, and a flags
byte. The usage is 6 for a `TEXCOORD`, `COLOR` or `InstanceID` element and 7 for an
`SV_ClipDistance` one. Flags bit 0 is set for an output exported as 16-bit floats, and bit 1 as
well when the parameter holds two registers' values, the second register then named in byte 3:
13,751 outputs in the first 2,500 programs, 3,100 of them 16-bit, nearly all of those (1,949 of
the first 1,500 programs') pairs, such as `COLOR0` and `COLOR1` in parameter 0. A position has no
record: it goes to export target `pos0`, and a clip distance also to `pos1`.

Source: observed: the fields against the listings of all 6,685 mesh programs
(`mesh_shader_max_output_vertices`, `mesh_shader_max_output_primitives`,
`mesh_shader_thread_group_size`, `mesh_shader_num_user_regs`,
`mesh_shader_output_primitive_type`, `num_input_semantics`; the output semantics' `usage`,
`usage_idx`, `param_idx`, `fp16_mode`, `fp16_pack2`, `usage_idx2`) and their `OSG1` signatures; the
root values read in the code at `s8` plus the record's SGPR (all 167,232 non-sampler root records
of the first 800 programs; the smallest moves its table address in `s17`, root SGPR 9, into
`s10`); the exports (`exp pos0`, `exp pos1`, `exp param0`...) and `v_pack_b32_f16` before a
paired parameter's export.
Used by: `tempo_shader::metadata::{read, StageInfo::Mesh}`.

## A vertex program's inputs and outputs are records naming signature registers

At D + 0x24 are 32 input records of 5 bytes, their count at D + 0xc4: a usage (6 in all), a register of
the `ISG1` signature, a component mask, the first VGPR the input's data is in after the vertex
fetch, and its component count less one. At D + 0xc8 are 32 output records of 6 bytes, their
count at D + 0x188: a usage (6), a register of the `OSG1` signature, the export parameter it goes to, and
three zero bytes. For example a vertex program with a fetch has inputs `POSITION` (`ISG1`
register 0) in `v4` to `v6`, `COLOR` in `v8` to `v11` and `TEXCOORD` in `v12` and `v13`, and
exports `COLOR0` (`OSG1` register 1) as parameter 0 and `TEXCOORD0` as parameter 1. The position
goes to export target `pos0`.

Source: observed: the records against the listings' input and output semantics (`usage_idx`,
`channel_mask`, `data_vgpr`, `data_size`, `param_idx`) and the containers' signatures; the
programs' `exp param0`... and `exp pos0` instructions.
Used by: `tempo_shader::metadata::{read, StageInfo::Vertex}`.

## A pixel program's inputs are records naming signature registers and the attribute they are read from

At D + 0x24 are 32 input records of 8 bytes, their count at D + 0x124: a usage (6), a register of the
`ISG1` signature, a component mask, the attribute number the code's interpolation instructions
read it as (`attr0`...), two zero bytes, the parameter slot it is linked from, and flags: 2 for
an interpolated input, 1 for a flat one (read with `v_interp_mov_f32`). After them come the
pixel program's registers: `SPI_SHADER_PGM_RSRC2_PS` at D + 0x128, `SPI_PS_IN_CONTROL` at
D + 0x130, `SPI_PS_INPUT_ADDR` at D + 0x134 (2, the centre's perspective barycentrics, in all five, which the
code reads as `v0` and `v1` in `v_interp_p1_f32` and `v_interp_p2_f32`). A pixel program after the
first screen has 0x302: bits 8 and 9 add the pixel's position, x and y as floats, in the VGPRs
after the barycentrics, `v2` and `v3`; its code converts both to integers (`v_cvt_i32_f32`) and
keeps their low 6 bits, the texel of a 64x64 tile.

Source: observed: the records against the listings' input semantics (`usage_idx`, `input_idx`,
`flat_shade`, `linear`, `param_slot`) and registers, and the code. Public: "RDNA 2", the
`V_INTERP_P1_F32` and `V_INTERP_P2_F32` descriptions (the I and J barycentrics in their vector
source); Mesa, `src/amd/registers/gfx10.json` (`SPI_PS_INPUT_ENA`, whose fields
`SPI_PS_INPUT_ADDR` shares: `PERSP_CENTER_ENA` bit 1, `POS_X_FLOAT_ENA` bit 8, `POS_Y_FLOAT_ENA`
bit 9).
Used by: `tempo_shader::metadata::{read, StageInfo::Pixel}`.

## A pixel program's colour export sites and their replacements per format are eight tables after its registers

At D + 0x148 is the length in words of an export site (6). From D + 0x14c come eight tables of 0x194 bytes,
one per render target: a signed 4-byte word offset of the site in the code (−1 for a target the
program does not write), then ten sequences of ten words, the site's code for each colour export
format in the hardware's order `ZERO`, `32_R`, `32_GR`, `32_AR`, `FP16_ABGR`, `UNORM16_ABGR`,
`SNORM16_ABGR`, `UINT16_ABGR`, `SINT16_ABGR`, `32_ABGR` (only the first 6 words of each used).
The code holds the `FP16_ABGR` sequence at the site; `32_ABGR` exports the four 32-bit channels
themselves (`exp mrt0, v2, v3, v4, v5 done vm` where the packed form exports `v0` and `v1`).

Source: observed: the five pixel programs' tables against the listings' export patches (offsets
12, 28, 41 and 47 for target 0, −1 for the others; each sequence word for word).
Used by: `tempo_shader::metadata::{read, StageInfo::Pixel}`.
