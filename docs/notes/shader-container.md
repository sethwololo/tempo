# Program containers

The title's programs reach `CreatePipelineState` and `CreateConsoleComputePipelineState` as DXBC
containers (docs/notes/d3d12-pipelines.md). Observed in the eleven containers the title binds
before its first screen (kept in `local/`, never in the repo), and compared with their listings
by the console compiler's `dxc -dumpbin`.

## A container is the public DXBC layout: a header, part offsets, then parts of a four-character code and a size

The container starts with `DXBC`, a 16-byte digest, a 2+2-byte version, its size in bytes and its
part count, then one 4-byte offset per part (from the container's start). Each part is a
four-character code, a 4-byte size, then that many bytes. The title's programs have the parts
`SFI0`, `ISG1`, `OSG1`, `PSV0`, `HASH`, `DXIL` and `PRIV`. `HASH` is a 4-byte flags word and a
16-byte digest.

Source: public:
https://github.com/microsoft/DirectXShaderCompiler/blob/main/include/dxc/DxilContainer/DxilContainer.h
(`DxilContainerHeader`, `DxilPartHeader`, `DxilShaderHash`); observed: the eleven containers.
Used by: `tempo_shader::container::{parts, part}`.

## `ISG1` and `OSG1` are the public program signatures: the program's inputs and outputs by semantic

Each is a 4-byte element count and the 4-byte offset of the elements (8), then 32-byte elements:
stream, the offset of the semantic's name in the part, semantic index, system value, component
type, register, mask, the read or never-written mask, 2 bytes of padding and the minimum
precision, then the names. In the eleven every stream and minimum precision is 0; the compute
program's signatures are empty; for example the smallest vertex program reads `SV_VertexID`
(system value 6, uint) in register 0 and writes `SV_Position` (system value 1) and `TEXCOORD0`.

Source: public: `DxilProgramSignature` and `DxilProgramSignatureElement` in DXC's
`DxilContainer.h` (above); observed: the eleven containers.
Used by: `tempo_shader::container::{read, Element}`.

## The DXIL part has a program header whose version gives the stage and shader model, and no bitcode

The `DXIL` part begins with the public program header: a version word, the program's size in
4-byte words, then a bitcode header (`DXIL`, a DXIL version, the bitcode's offset from that
header and its size). The version word is the shader kind shifted left 16, the model's major
version shifted left 4, and its minor version: 0x66 (pixel, 6.6), 0x10066 (vertex) and 0x50066
(compute) in the eleven. The "bitcode" there is 4 bytes, `NOBC`: the program has no DXIL.

Later the title binds mesh programs, of version 0xd0066 (kind 13, mesh, 6.6): 6,685 distinct ones
in its graphics pipelines up to its first 3D frame, none with an amplification program. Their
containers have the same parts as the others (`SFI0 ISG1 OSG1 PSV0 HASH DXIL PRIV`), with an
`ISG1` of no element, and the same `DXIL` part.

Source: public: `DxilProgramHeader`, `DxilBitcodeHeader`, `EncodeVersion` and `DXIL::ShaderKind`
in DXC's `DxilContainer.h` and `DxilConstants.h` (same repository); observed: the eleven
containers, and the mesh programs' containers kept as their pipelines were made.
Used by: `tempo_shader::container::read`.

## After the bitcode header, an `XDAT` table locates the program's native code, compressed in an `XBCH` block

Right after the bitcode header (24 bytes into the part's data) is `XDAT`, a 4-byte count (3 in
all eleven) and the offset of a table of that many entries (0x24 in all eleven). Each entry is a
type, an offset and a size, 4 bytes each, offsets counted from the start of the part's data:

| Type | Size | What is there |
|---|---|---|
| 0x12 | 16 | 16 bytes, not the `HASH` part's digest |
| 0x0d | 24 + compressed size | an `XBCH` block |
| 0x07 | 28 | a second program header (the same version word) whose bitcode is the same `NOBC` |

An `XBCH` block is `XBCH`, a 4-byte word (3 in all eleven), the compressed size and the
uncompressed size (8 bytes each), then a zlib stream (RFC 1950) of the compressed size, which
inflates to exactly the uncompressed size.

Source: observed: the eleven containers' bytes; the inflated sizes equal the sizes in the block.
Public: https://www.rfc-editor.org/rfc/rfc1950 (zlib).
Used by: `tempo_shader::container::read`.

## The inflated block is `FSSM`, then a body whose stage record gives the native code's offset and size

The inflated bytes begin with `FSSM`, a 4-byte word (0x101 in all eleven), the size of the rest
(the inflated size less 16) and a 4-byte zero. The rest, the body, has a record for the program's
stage (docs/notes/shader-metadata.md: at 0xb0 in all eleven) that starts with two 8-byte words:
an offset from the body's start and a size. There lie the program's native code:
in each of the eleven, the size is the listing's `code_size_in_bytes`, and the words there are
the instruction words of the listing's first `shader main` section in order, little-endian, from
its two `v_nop_xbox_data` to the `s_code_end` padding that ends it (3,232 words for the compute
program, 64 to 96 for the others). Elsewhere the body holds what the listing prints about the
program (registers, root signature layout, semantics); which bytes mean what is noted where it is
used.

Source: observed: the eleven containers, inflated, against their listings (e.g. the smallest
vertex program: code at body offset 0x2f8, 384 bytes, first words `D580267F 03FF29A6 EC4460CD`).
Used by: `tempo_shader::container::read`, `tempo_shader::metadata::code`.

## A pixel program's colour export is a six-word site, with replacements listed per render target format

The five pixel programs' listings give an `export_patch_code_size` of 6 and an `export_patch[0]`
at a word offset into the code (12, 28, 41 and 47), then ten six-word sequences, one per format
name (`ZERO`, `32_R`, `32_GR`, ...), each a short program of its own in the listing. In the code
itself the six words there are the same in all five: two `s_nop`, two `v_cvt_pkrtz_f16_f32`
packing the colour to 16-bit floats, and an `exp mrt0 ... compr` (`BF800000 BF800000 5E000702
5E020B04 F8001C0F 00000100`). The replacements are what this site becomes for other formats of
the render target; the metadata keeps them (docs/notes/shader-metadata.md).

Source: observed: the five pixel programs' code against their listings.
Used by: `tempo_shader::metadata::read`.

## The native code is GFX10 (RDNA 2) machine code, in 32-bit little-endian words

The listings name the instruction set GFX10, and the words decode as AMD's RDNA 2 encodings:
instructions of one or two 32-bit words, some followed by a 32-bit literal.

Source: public: AMD, "RDNA 2 Instruction Set Architecture",
https://gpuopen.com/download/rdna2-shader-instruction-set-architecture.pdf (linked from
https://gpuopen.com/amd-isa-documentation/); observed: the listings.
Used by: `tempo_shader::container::Program::code`.
