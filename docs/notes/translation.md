# Translating a program to HLSL

How `shader` turns a program's native code (docs/notes/gfx10-isa.md) and metadata
(docs/notes/shader-metadata.md) into HLSL that the Windows SDK's DXC compiles (docs/notes/dxc.md).
What each instruction computes is from AMD's "RDNA 2" manual (chapter 12; RDNA 1 for
`V_MAC_F32`), what HLSL does from Microsoft's HLSL reference. A construct outside what is noted
here leaves the program out, naming the program and the instruction (below).

## A program that does not translate is left out, and so is the work of its pipelines

A program with a construct the translation does not know, or whose HLSL DXC or its validator
refuses, is left out: the reason, naming the program and the instruction, is logged once, and no
host pipeline is made from it. A draw or dispatch with a pipeline that has a left-out program sets
nothing on the host list and is skipped, and the frame's statistics count the work skipped. The
title's other work goes on: what the skipped work would have written stays as it was, a picture
partly wrong rather than none. What the CPU side does not know still panics.

Source: the project's decision for the GPU (a stop at each untranslated program kept the title from
showing what the rest of its work does).
Used by: `tempo_shader::translate::{translate, rectangles, Untranslated}`,
`tempo_gpu::translation`, `tempo_gpu::pipeline::host`, `tempo_gpu::stats::LEFT_OUT`.

## One host invocation runs one lane of the console's wave, with every lane active

The console runs a program as a wave of 64 lanes: a VGPR holds one value per lane, an SGPR one
value for the wave, and the 64-bit EXEC mask says which lanes an instruction writes. The
translation gives each lane its own invocation: VGPRs, SGPRs and SCC become variables of the
invocation (an SGPR's value is the same in every invocation, since every one computes it from the
same values), and a 64-bit lane mask (VCC, or a pair of SGPRs a compare writes) becomes a bool,
the invocation's own lane's bit.

The eleven programs never narrow EXEC (later programs do; see below): the pixel programs save it, widen it with `S_WQM_B64`
(whole quad mode, so that helper lanes compute derivatives) and restore it, and nothing else
writes it. A host pixel shader runs its helper lanes anyway, and a helper's outputs are dropped,
so every lane is taken as active everywhere: an instruction that would make EXEC depend on data
panics. Without a narrowed EXEC, and with no instruction that reads other lanes, the host's wave
size does not matter.

`V_READFIRSTLANE_B32` writes an SGPR from a VGPR: the value of the first lane in EXEC. The
invocations do not share lanes, so the translation gives it only for a VGPR every lane holds alike
(or, under a narrowed EXEC, every lane in EXEC, through its shadow); any other panics.

Source: public: "RDNA 2", sections 3.1 to 3.3 (wave, EXEC, VCC), `S_WQM_B64`, `V_READFIRSTLANE_B32`. Observed: EXEC's
writers in the eleven. Public:
https://microsoft.github.io/DirectX-Specs/d3d/HLSL_ShaderModel6_6.html, `IsHelperLane()`:
"Helper lanes are nonvisible pixels that are executing due to gradient operations or discarded
pixels".
Used by: `tempo_shader::translate`.

## A lane reads another lane's value through the group's shared memory, in groups of one wave

Compute programs after the first mesh pipeline read other lanes. `28e627a30d282d75` (8 x 8
threads, one wave of 64, each lane a pixel `x + 8y` of its block) averages each 2 x 2 block with
`DS_SWIZZLE_B32` (xor 1, 8 and 9, then 2, 16 and 18: the neighbours in x, y and both), and reads
lanes 0, 4, 32 and 36 into SGPRs with `V_READLANE_B32` for the next level (docs/notes/gfx10-isa.md).

The host's invocations of a group share `groupshared` memory, whatever its wave size. So a read of
another lane writes the value into `groupshared uint lanes[64]` at the invocation's index in the
group (`SV_GroupIndex`, the lane in a group of one wave), waits for the group
(`GroupMemoryBarrierWithGroupSync`), reads the lane it asks for, and waits again so that the next
such read does not overwrite it early. The translation's control flow is the same in every
invocation of the group (a branch is taken alike in every lane, EXEC is a variable), so every
invocation reaches each wait. A swizzle reads lane `(index & 32) | (((index & and) | or) ^ xor)`,
writing 0 for an invocation out of EXEC; a lane read reads lane `S1 & 63`, whatever EXEC; either
reads the value itself when it is the same in every lane. A read of another lane outside a
compute or mesh program, or in a group of other than 64 threads, panics, as does a swizzle in
another mode.

`IMAGE_SAMPLE_L` takes its level after the coordinates and samples with it anywhere
(`SampleLevel`), as `IMAGE_SAMPLE_LZ` does with level 0.

Source: public: "RDNA 2", section 12.13.1 and the description of `V_READLANE_B32`;
https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/sv-groupindex,
https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/groupmemorybarrierwithgroupsync;
observed: the listings of `28e627a30d282d75` and `c7e49af0a6313bc9` (GDK `dxc -dumpbin`) and their
metadata (8 x 8 threads).
Used by: `tempo_shader::translate` (`Translator::{swizzle, readlane, other_lane}`).

## A gather reads one channel of 2 x 2 texels, a relative move a VGPR M0 picks, a carry add VCC

The compute program `bf579e354dab795c` (8 x 8 threads) writes BC3 blocks, one per thread, as four
32-bit words that a copy then puts in a BC3 texture (docs/notes/d3d12-command-lists.md). It reads
the source texels with `IMAGE_GATHER4_LZ` and `IMAGE_GATHER4_LZ_O`, picks values out of runs of
VGPRs with `V_MOVRELS_B32`, and adds across 64 bits with `V_ADD_CO_CI_U32`
(docs/notes/gfx10-isa.md).

- A gather at level 0 is HLSL's `Gather{Red,Green,Blue,Alpha}` of the channel its DMASK names, on
  the sampler it names, at its normalized coordinates; its four values go to the four data VGPRs
  whatever the mask. The `_O` form's offsets are sign-extended from their six bits
  (`(int)(o << 26) >> 26` and `(int)(o << 18) >> 26`) and given as the gather's offset, which the
  host takes from a variable. A gather of more than one channel, with 16-bit or unnormalized
  coordinates, or of another dimension, panics.
- `V_MOVRELS_B32` reads the VGPR M0 past its source. The translation's VGPRs are variables, which
  an index cannot reach, so the move is a chain of selects on M0, one for each VGPR from the
  source up to the highest the program names (counting four from each memory instruction's data
  VGPR, a load of up to four dwords); M0 past them gives 0.
- `V_ADD_CO_CI_U32` in VOP2 adds its two sources and VCC's bit, and sets VCC to the carry out:
  set when the sum of the sources wraps, or when it is all ones and the carry in is set. A lane out
  of EXEC writes 0 to VCC, as a compare does. Its VOP3 form (a carry in another SGPR pair) panics.

`V_MOVRELD_B32` is the other way: the source is written to the VGPR M0 past the destination,
as one select on M0 for each VGPR from the destination to the highest the program names (the
source read once, before any is written); M0 past them writes none. `V_MAD_F32` is `S0 * S1 +
S2`, as `V_MAC_F32` is, where the fused forms are `mad`.

An instruction in SDWA form computes its result as the plain one, then writes it to the part of
the VGPR `DST_SEL` names: `((e) & mask) << shift`, with the rest zero, or for `UNUSED_PRESERVE`
the rest kept from the VGPR. Only a VOP1 with a whole first source and no modifiers is decoded
(docs/notes/gfx10-isa.md); the moves relative to M0 and the carry add panic in it.

Source: public: "RDNA 2", the descriptions of those instructions in chapter 12 and section 8.2.5;
observed: the listing of `bf579e354dab795c` (GDK `dxc -dumpbin`), its translation, offsets read
from a VGPR included, compiling and validating (`tempo translate`), and the run past it to the
copy of its words.
Used by: `tempo_shader::translate` (`Translator::{mimg, movrels, movreld, add_carry, sdwa_place}`, `vgprs`).

## An if/else on per-lane data narrows EXEC, and each lane keeps what it held outside it

Bink's second pixel program converts each color channel with an if/else written through EXEC:
1. `S_MOV_B64 s[0:1], EXEC` saves the lanes;
2. `V_CMPX_LT_F32` sets EXEC to the lanes where the compare holds (and keeps the others out);
3. the then-part writes VGPRs;
4. `S_ANDN2_B64 EXEC, s[0:1], EXEC` takes the saved lanes the then-part did not;
5. the else-part writes the same VGPRs;
6. `S_MOV_B64 EXEC, s[0:1]` restores the lanes.

No branch is taken: both parts run, each under its EXEC.

The translation keeps EXEC as the invocation's own bit (`exec`) while it is narrowed:
- a VGPR write under it keeps the old value in lanes out of it (`v = exec ? (new) : v`);
- a compare writes 0 for lanes out of it;
- a mask saved from it is its bit;
- restoring a saved full mask makes EXEC full again.

An export, an image store, an interpolation or `S_WQM_B64` under a narrowed EXEC panics. So does
writing a VGPR whose old value is not a plain value (an interpolation's half, a barycentric).
SCC after `S_ANDN2_B64` is unknown, and a branch on it panics.

Source: public: "RDNA 2", sections 3.3 (EXEC: "the instruction is executed only for lanes whose
EXEC bit is set"), the SOP2 and VOPC descriptions; observed: the listing of the program (GDK
`dxc -dumpbin`), with the six steps above around each of three channels.
Used by: `tempo_shader::translate` (`State::exec`, `write_v`, `set_exec`).

## A branch on VCC is taken alike in every lane only when VCC is uniform

`S_CBRANCH_VCCZ` branches when no lane's VCC bit is set, `_VCCNZ` when one is; the compute
program precedes each with `S_AND_B64 VCC, EXEC, X`, where X is a compare of values the program
computed from SGPRs and constants only, so every lane's bit is the same and the branch is that
bit. The translation tracks which VGPRs and masks are uniform (computed only from SGPRs,
constants and uniform VGPRs) and branches on the lane's own bit; a branch on a mask that may
differ between lanes panics. `S_CBRANCH_SCC0`/`SCC1` branch on SCC, an SGPR-side value, uniform
by construction.

All the eleven's branches go forward. The translation emits the code's blocks in order, each
under a flag its predecessors set; a backward branch panics.

Source: public: "RDNA 2", the SOPP table (`S_CBRANCH_*`); observed: the 45 branches of the
eleven (all forward) and the compares before the compute program's VCC branches.
Used by: `tempo_shader::translate`.

## A region an empty EXEC skips runs with EXEC empty, and what it writes to SGPRs is unknown after it

Bink's compute programs nest ifs through EXEC (`V_CMPX`, `S_ANDN2_B64`, a restore), and follow
each narrowing with `S_CBRANCH_EXECZ` to the end of the part it starts: the wave skips the part
when no lane is left. Whether it does depends on the whole wave, which one invocation cannot know.
So the branch is never taken: the part runs, with EXEC as it is. When EXEC is empty that changes
no lane's VGPRs (each write keeps the old value of lanes out of EXEC) and stores nothing (an
`image_store` under a partial EXEC stores only where `exec` is set). What differs is the scalar
side, which the console skipped: every SGPR, M0 and VCC written between the branch and its
target holds `Skipped` there, and a read of one panics; SCC is unknown. A branch from inside the
part past its target, or the program's end inside it, panics too.

## A VCC branch on a mask of scalar-computed values is uniform once EXEC is known to hold a lane

The same programs branch with `S_AND_B64 VCC, EXEC, s[n:n+1]` and `S_CBRANCH_VCCNZ`, where
`s[n:n+1]` is a compare of a VGPR the program computed, under the narrowed EXEC, from SGPRs and
constants only. VCC is then not the same in every lane (lanes out of EXEC hold 0), but the
console's branch is: VCC has a lane set exactly when the compare holds in the lanes in EXEC, as
long as EXEC holds a lane, which an `S_CBRANCH_EXECZ` that fell through since EXEC last changed
guarantees.

The translation keeps, beside such a VGPR, a shadow `w<n>`: the same computation from the
shadows of its sources, which gives in every invocation the value every lane in EXEC holds. A
compare of shadowed values has a shadow `wk<n>`. A shadow stays valid while EXEC only narrows (a
`V_CMPX`); a write to EXEC that may take other lanes (a restore, an else) drops them all. The
branch then tests `vcc_any`, the mask's shadow, in every invocation alike; without a shadow, or
without a lane known in EXEC, it panics as before.

The else is the one write to EXEC that keeps shadows: `S_ANDN2_B64 EXEC, s, EXEC` takes lanes
the then did not, which hold what the then's writes found. A VGPR that held one value in every
lane when the then first wrote it is saved there as `o<n>` (until EXEC next changes), and the
else starts with `w<n> = o<n>`. The pixel program `211211b9d629981a` reads such a VGPR with
`v_readfirstlane_b32` in an else, at 0x678.

Source: public: "RDNA 2", sections 3.3 (EXEC) and 4 (program flow: `S_CBRANCH_EXECZ`,
`S_CBRANCH_VCCNZ`), the SOP2 and VOPC descriptions; observed: the listings of Bink's two compute
programs (`a133bf0a24aff410` and `4c0ac499ad613809`): each `S_CBRANCH_VCCNZ` follows an
`S_CBRANCH_EXECZ` with no EXEC write between, and its mask compares a VGPR computed from
`s_buffer_load` results and constants; the listing of `211211b9d629981a` for the else.
Used by: `tempo_shader::translate` (`State::skips`, `State::w`, `State::kw`, `State::old`,
`shadow_of`, `terminator`).

## A loop on a uniform condition is a host loop, its body translated until the state it starts with covers every pass

The mesh programs loop: 1,036 of the 6,685 the title binds before its first 3D frame branch
backward, 2,817 times on SCC (`S_CBRANCH_SCC0`), 351 on SCC set, once on VCC, and 2,254 times on
`S_CBRANCH_EXECNZ`, a loop each lane leaves on its own. The first mesh program the title draws
with (`57da390ce16ade12`) walks a constant buffer's entries with an SGPR counter until it reaches
a count, also loaded:

    s_mov_b32 s19, 0
    label_04E0: ... s_add_i32 s19, s19, 1; s_cmp_ge_u32 s19, s27; s_cbranch_scc0 label_04E0

A loop on SCC, or on VCC where a forward branch on it would be allowed (above), is taken alike in
every lane, so it is a host loop: the blocks from the head to the last branch back to it are
emitted inside `[loop] for (;;) { ... if (!reach_<head>) break; }`, each block clearing its own
`reach_` flag when it runs, so that a branch back sets the head's flag for the next pass and a
block runs once per pass it is reached in. A branch out of the loop sets a flag after it, as any
forward branch.

What the translation knows at the head (an SGPR's value, a mask's uniformity...) must hold on
every pass. The body is translated first with the state the loop is entered with; if the branches
back leave a state that differs (the counter, 0 on entry, is unknown after `S_ADD_I32`), it is
translated again from the head with the two joined, until joining changes nothing. The join only
forgets, so this ends.

A loop may be entered past its head: the pixel program `211211b9d629981a` branches from 0x118
to 0x128, inside its loop 0x120..0xc60. Such a branch comes from before the head (one from after
the loop would be a branch back, a loop of its own overlapping this one). The loop is opened at
its head all the same; on the first pass the head's flag is not set, so its blocks are skipped
up to the one the branch reached. Its body is then first translated with no state at the head
(only the blocks the branch reaches have one), and again with what the branches back leave.

A loop on `S_CBRANCH_EXECNZ`, a branch backward on anything else, and two loops that overlap
without one holding the other panic.

Source: public: "RDNA 2", section 4 (program flow: the branch target is the next instruction's
address plus 4 times the signed 16-bit offset; `S_CBRANCH_SCC0`/`SCC1`, `S_CBRANCH_EXECNZ`) and
the SOP2 description of `S_ADD_I32`; observed: the branches backward in the mesh programs'
listings (GDK `dxc -dumpbin`), the loop above, and the branch into `211211b9d629981a`'s loop.
Used by: `tempo_shader::translate` (`Loop`, `Translator::end_block`, `Translator::reach`).

## A loop has one way out, where the iteration limit leaves too

The translation stops a lane that runs a loop past an iteration limit (4,096 passes in a compute
program, 256 in a vertex or mesh program, 128 in a pixel program). Where the loop's test is its
branch back, the limit joins that branch's condition and a lane at it leaves by the loop's own
way out. The console's compiler often branches back to a block of its own before the head that
only sets EXEC and runs into the head: CS_SortRayTiles (`a1bf269d5b19f025`) branches back at
0x11c to 0xd8 (`s_and_b64 exec, s[6:7], s[4:5]`), which runs into its head at 0xe0. The limit was
tested in that block, and a lane at it went to the program's end: a second way out of the loop.

Observed in play (2026-12-12, RTX 4090): with that second way out, the host's compiler did not
join the lanes of a host wave that left the loop in different passes before the code after it.
The program's first loop (0xe0 to 0x11c) takes one pass for each word of the thread's share of
a list, and after it each console wave sums its threads' counts (the DPP prefix sum at 0x138 to
0x1a8, translated as a host-wave prefix sum and total). In the host wave where the list ends, the
lanes leave after different numbers of passes, and the sums came out of part of the wave: the
sorted list then held some words twice and lacked others, and at night the volumetric light
around street lamps showed rows of blocks. With its four loops' limits raised to 2^24 and the
second way out kept, the blocks stayed; with no limit, each loop having one way out, the
picture was clean.

So where the branch into such a block (one that only jumps back to the head, and that only this
branch enters) has its other way outside the loop, the limit is tested on that branch: a lane at
the limit leaves by the loop's way out and goes on after the loop, as one in a loop whose test
is its branch back does. The block then jumps back unconditionally. Any other loop keeps the
test in its block before the head, and its way to the program's end (a pixel discards).

Source: observed (the title's program in play with each of the three translations, given in its
place; its listing, `tempo shader-info --disasm`).
Used by: `tempo_shader::emit::lower` (`LOOP_LIMIT`, `Lower::jump_latch`, `Lower::exit`).

## Resources are declared where the programs' loads name them, and a pipeline's root signature is made from its programs

On the console a root signature only says which user SGPRs carry which root argument; a program
reads a descriptor from where its own metadata says (docs/notes/shader-metadata.md), and nothing
checks that against the root signature the pipeline was made with. The title relies on it: one
of the first screen's pipelines is made with a root signature whose one table holds a single CBV
(`b27`, space 1), while its vertex program loads SRV `t7` and CBV `b0` of space 1 from 0 and 64
bytes into that table, and its pixel program a texture.

So the translation declares each table resource at the register and space its descriptor-load
record names, and reports it with the root parameter whose table it comes through and its slot
there: a descriptor load reads from the table's address in a user SGPR at an immediate byte
offset, which in all eleven is the used-resource record's table offset (in dwords) times 4, a
multiple of 32 bytes, the 8 dwords of a descriptor's slot. `gpu` makes the host's root signature
of a pipeline when the title first binds it: the title's parameters in their places (root
arguments keep their indices), each table's ranges replaced by its programs' resources at their
slots, visible to the stages that read them; a table no program reads has none. A root
descriptor (used-resource record of root kind 1) is declared at the register and space the
title's root signature gives that parameter, which the host's keeps: not the record's, which
need not agree (the first mesh program's root SRV record is `t0`, and the parameter it is bound
through `t1` of space 3; declared at `t0`, the host refuses the pipeline, its debug layer saying
"Shader SRV descriptor range (BaseShaderRegister=0, NumDescriptors=1, RegisterSpace=3) is not
fully bound in root signature"). Root constants (used-resource and root records of root kind 0)
are in their user SGPRs one dword each, the first from dword 0 of the parameter's constants (a
record from another dword panics); the translation reads them from a `cbuffer` at the register
(`b`) and space the title's root signature gives that parameter, one `uint` per dword, which the
host fills with the root constants the title sets. A parameter that holds something else than
the program reads through it (a table, a CBV where it reads a root SRV...) panics. `tempo
translate`, without a root signature, takes each parameter as the program's records give it, in
space 0. The sampler heap's
address is read only by a sampler's load (below); any other use of it panics.

The descriptor's use gives the declaration:

| Resource | Used by | HLSL |
|---|---|---|
| CBV | `s_buffer_load_dword*` at a byte offset; `buffer_load_dword*` with `idxen` | a `ByteAddressBuffer` at `t` of the register's number, in the title's space plus 8192 |
| SRV structured buffer | `s_buffer_load_dword*` at a byte offset | a `ByteAddressBuffer` (indexed with the used-resource stride) |
| root SRV | a buffer descriptor the code builds from its address | `ByteAddressBuffer` |
| SRV `Texture2D` | `image_sample`, `image_sample_lz`, `image_sample_l`, `image_load`, `image_load_mip` (`Load` at its level) | `Texture2D<float4>` |
| SRV `Texture3D` | `image_sample`, `image_sample_lz` (Bink's color table) | `Texture3D<float4>` |
| SRV `Texture2DArray` | `image_load` of dimension `2D_ARRAY` (x, y, slice) | `Texture2DArray<float4>` |
| UAV `Texture3D` | `image_load`, `image_store` | `RWTexture3D<float4>` |
| UAV `Texture1D` | `image_store` (Bink's compute programs) | `RWTexture1D<float4>` |
| UAV `Texture2D` | `image_load`, `image_store` of dimension 2D (the compute programs after the first mesh pipeline) | `RWTexture2D<float4>` |

A scalar buffer load reads the dwords at base + offset (+ SOFFSET); a buffer load with `offen`
reads at base + the VGPR's byte offset, with `idxen` at base + index × stride. A buffer
descriptor's stride is bits 48 to 61, the swizzle bit 63, the records' count dword 2, and dword
3's bit 23 adds the lane id to the index; the smallest vertex program builds one around a root
descriptor's address with stride 1, 0xFFFFFFFF records and none of the others, which is a raw
buffer. A CBV's descriptor is used with `idxen` by one vertex program, indexing an array of
`float4` in a constant buffer by an integer it computes: a constant buffer is read in 16-byte rows
(DXC compiles an indexed read of one to `cbufferLoadLegacy` of a row index), so that CBV's
descriptor has a stride of 16 bytes.

The view the title makes of such a buffer may be raw (`D3D12_BUFFER_SRV_FLAG_RAW`, elements of 4
bytes) or structured (no flag, `StructureByteStride` set: Bink's compute programs read their
parameters through one of stride 32); either way the bytes it sees start `FirstElement` elements
from its address and span `NumElements`, and the host's view of them is raw.

Source: public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_buffer_srv
(FirstElement, NumElements, StructureByteStride, Flags); "RDNA 2", sections 7.2.1 (scalar memory addressing: "Stride is used only for
memory address bounds checking"), 8.1.5 to 8.1.8 (buffer addressing and the buffer resource
table); observed: the eleven's code and metadata, the root signatures the title makes and the
pipelines it binds them with (logged by `tempo run`), DXC 1.9.2602's output for an indexed
`ConstantBuffer` of `uint4` rows, and the host debug layer's message 1244 on the first mesh
pipeline (`TEMPO_D3D12_DEBUG=1`).
Root constants: public:
https://learn.microsoft.com/en-us/windows/win32/direct3d12/using-constants-directly-in-the-root-signature
("They appear in High Level Shading Language (HLSL) as a constant buffer"; arrays are not
permitted in it); observed: the dither pixel program after the first screen, whose root record
(kind 0, `s9`, 2 SGPRs, register 500, parameter 1) and used-resource record (a CBV of root kind 0
at register 500) match its listing's `ROOT_CONSTANT` layout, and whose code shifts `s9` into the
byte offset of a sampler.
Used by: `tempo_shader::translate::{translate, TableRange, Spaces, Parameter}`,
`tempo_gpu::root::RootSignature::for_programs`.

## The host's root signatures let shaders index a heap only where a program does

A root signature of the title's may carry `CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED` (0x400) or
`SAMPLER_HEAP_DIRECTLY_INDEXED` (0x800): the text's pipelines' does carry the second. The host
then requires a sampler heap to be set before the root signature is (its debug layer: "SetDescriptorHeaps
must be called to bind a sampler descriptor before setting a root signature with
D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED flag"). The translations index the
sampler heap where a program samples from it, and the view heap where a program loads a texture
from it (both below): the host's root signature of a pipeline with such a program keeps the
flag, and the title's must have it (else it panics); every other pipeline's has it cleared. Every
host list sets a sampler heap of ours with its view heap before any root signature.

Source: public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_root_signature_flags;
observed: the host's debug layer (message 1419) on the text's first draw under
`TEMPO_D3D12_DEBUG=1`.
Used by: `tempo_gpu::root::RootSignature::for_programs`, `tempo_gpu::record::Recorder`.

## Constant buffers and structured buffers are read as raw bytes

On the console a CBV and a structured buffer are both a buffer descriptor (base, stride, records)
that the code reads dwords from at byte offsets; nothing requires the base to be aligned beyond
the dword. The title places its constant buffers in its per-frame ring at 16-byte multiples: on
the first screen at addresses ending in 0x210, 0xaa0 and 0x7c0, of 0x60, 0x40 and 0x1e0 bytes. The
host's constant buffer views need more: "CB size is required to be 256-byte aligned", and its
constant `D3D12_CONSTANT_BUFFER_DATA_PLACEMENT_ALIGNMENT` is 256 for their location. A raw view of
a buffer needs only `D3D12_RAW_UAV_SRV_BYTE_ALIGNMENT`, 16 bytes, for its first byte.

So the translation declares both as a `ByteAddressBuffer` and reads every dword with `Load` at its
byte offset, an indexed load at index × the descriptor's stride (16 for a CBV, the used-resource
stride for a structured buffer). The host's table range for either is a shader resource view; a
CBV keeps its register's number as a `t` register in the title's space plus 8192, apart from the
title's own shader resources, a space no root signature of the title's uses (one that uses 4096 or
above panics). `gpu` gives each a raw view (`R32_TYPELESS`, `D3D12_BUFFER_SRV_FLAG_RAW`) of
exactly the bytes the title's view covers, in the GPU's copy of its buffer
(docs/notes/gpu-memory.md); a view whose first byte in its buffer is not a multiple of 16, or
whose size is not whole dwords, panics. A read past those bytes gives 0, as a read past a buffer
descriptor's records does on the console.

A raw load on the host reads at an address "which must be a multiple of 4". The console's buffer
loads read a dword at whatever byte offset the code computes, and the title's code computes
offsets that are not: on NVIDIA the loads at those offsets stop the device, the crash dump naming a
misaligned address. So every `Load` reads at its offset with the low two bits cleared (`& ~3u`),
the dword the offset falls in.

Source: public: https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/sm5-object-byteaddressbuffer-load
("The input address in bytes, which must be a multiple of 4"),
https://learn.microsoft.com/en-us/windows/win32/direct3d12/constants
(`D3D12_CONSTANT_BUFFER_DATA_PLACEMENT_ALIGNMENT` 256, `D3D12_RAW_UAV_SRV_BYTE_ALIGNMENT` 16),
https://learn.microsoft.com/en-us/windows/win32/direct3d12/creating-descriptors ("CB size is
required to be 256-byte aligned"), "RDNA 2" section 8.1.8 (out-of-range buffer reads return 0);
observed: the constant buffer views of the first screen's tables (`tempo run`, a local log of
each table's views); the device removed after the loading screen, its Nsight Aftermath crash dump
naming a "Misaligned Address Error" in a translated program, and gone with the offsets aligned
(`tempo run`, 2026-12-08).
Used by: `tempo_shader::translate::{CONSTANT_SPACE, TableView}`,
`tempo_gpu::root::RootSignature::for_programs`, `tempo_gpu::table::Tables`.

## A buffer's descriptor loaded from a table without a load record is read as raw bytes, in a space of its parameter

The first mesh program the title draws with (`57da390ce16ade12`) loads four descriptors from its
table, and its load records list three of them. The fourth, `s_load_dwordx4 s[8:11], s[14:15],
0x20` at 0x74, has a used-resource record at its offset (8 dwords into the table): a shader
resource, `t81`, of 4 dwords (the size of a buffer's descriptor), stride 1. The program reads it
only with buffer instructions (`s_buffer_load_dword`, `buffer_load_dword`), dwords at byte
offsets.

Such a load is read as raw bytes, as a constant buffer is (above): a `ByteAddressBuffer` through
the table's slot at its offset, at the used record's register. The record gives no register
space, and the root signature cannot: the one the title binds with that program has, in the same
table, `t12`, `t69`, `t20`, `t6` and `b0` of space 1, and none of the program's registers
(`t149`, `t81`, `t154`, `b21`), as the console does not check the one against the other (above).
So the space is one of ours, 12288 plus the root parameter's index, apart from the title's
spaces, the samplers' and the constant buffers'. Two programs of a pipeline that name one slot
differently panic where its root signature is made. A load whose used record at its offset is
anything else panics. An image's descriptor may also be 4 dwords (with R128), but an image
instruction on such a resource, or with R128, panics.

The compute program `c7e49af0a6313bc9` loads, at 0x78, eight dwords whose used record is an
unordered access view (`u6`, 8 dwords), and only reads and writes them with `image_load` and
`image_store` of dimension 2D. Such a load is an `RWTexture2D<float4>` at the record's register, in
the same space of ours; an image instruction of another dimension on it panics. The compute
program `bf579e354dab795c` loads, at 0x2c, eight dwords whose used record is a shader resource
(`t71`, 8 dwords), and gathers from them in 2D: such a load is a `Texture2D<float4>`, in the same
way.

Source: observed: the programs' code, load and used-resource records (`tempo translate`), their
listings (GDK `dxc -dumpbin`), and the ranges of the root signature it is bound with (`tempo run`,
the panic that named them when the space was looked up there); public: "RDNA 2", sections 8.1.8
(a buffer's resource, four SGPRs) and 8.2.6 (an image's, four or eight).
Used by: `tempo_shader::translate::UNLISTED_SPACE`.

## A typed buffer load converts the dword at its address by the instruction's data format

`TBUFFER_LOAD_FORMAT_XY` and `_XYZW` read their element in the data format the instruction names
(docs/notes/gfx10-isa.md). The first mesh program reads attributes of 8_8_8_8_UNORM and
16_16_SNORM, four bytes each: the translation loads the dword at the address and converts each
component as D3D's rules do, an n-bit UNORM value c to c / (2^n - 1), an SNORM value to
c / (2^(n-1) - 1) with the most negative value -1. A component the format lacks reads as 0, or 1
for w. Any other data format panics.

Source: public: "RDNA 2", the MTBUF instructions and section 8.2.8 (table 47);
https://learn.microsoft.com/en-us/windows/win32/direct3d10/d3d10-graphics-programming-guide-resources-data-conversion
("UNORM -> FLOAT", "SNORM -> FLOAT"); observed: the program's typed loads.
Used by: `tempo_shader::translate` (`Translator::mubuf`).

## A lane out of EXEC loads a root buffer at address 0

On the console a buffer load writes only the lanes in EXEC, and a lane out of it reads nothing,
whatever address its VGPR holds. Here every lane is an invocation that runs the load (above), and
a root buffer, a root shader resource view, has no bounds on the host: "Root descriptors do not
include a size limit, so there can be no out-of-bounds checking". So a lane out of EXEC that holds
a stale value as its offset reads wherever that value points. Under GPU-based validation a
program's root buffer load under a narrowed EXEC gave the debug layer's message 961
(`GPU_BASED_VALIDATION_ROOT_DESCRIPTOR_ACCESS_OUT_OF_BOUNDS`) at offsets near 1.16e9 bytes in a
root view of 0xd0000 bytes.

So a load from a root buffer under a narrowed EXEC takes the offset of a lane out of EXEC as 0:
the lane reads the view's first bytes, which are there, and what it reads is not kept. After this
a run gave no message 961.

Source: public: https://learn.microsoft.com/en-us/windows/win32/direct3d12/root-signatures-overview
("Root constants, descriptors and tables"); "RDNA 2", section 3.3 (EXEC); observed: message 961
with its offsets and view size in a local log of a `tempo run` under `TEMPO_D3D12_DEBUG=gbv`
(2026-12-08), and none in a run after the change.
Used by: `tempo_shader::translate` (`Translator::mubuf`).

## A sampler the code builds from constants is a static sampler of the pipeline's root signature

The pixel program that samples a texture writes its sampler's four dwords into `s0` to `s3`
from immediates (`s_movk_i32 s0, 0x400`, then `0x00c00000`, `0x18f00000` and 0) and samples
with them: the console's static samplers live in the code, so the root signature the pipeline is
made with need not have them (that pixel program's has none). The host has no samplers in code:
the translation declares each distinct sampler at `s0`, `s1`... of register space 4096, which no
root signature of the title's uses (one that does panics), and reports its dwords; `gpu` adds
the host's static sampler of each to the pipeline's root signature, visible to that program's
stage.

The dwords are an image sampler: clamp modes in bits 0 to 8, the anisotropy ratio in 9 to 11
(2: 4 to 1), min and max LOD (u4.8) in 32 to 43 and 44 to 55, the LOD bias (s6.8) in 64 to 77,
the magnification, minification and mip filters in 84 to 85, 86 to 87 and 90 to 91. That one is
wrap on every axis, anisotropic (aniso-linear magnification and minification, linear mips) at
4 to 1, LODs 0 to 12: the host's `D3D12_FILTER_ANISOTROPIC` with the same values. Border clamp
modes, a depth compare function, unnormalized coordinates, degamma, min/max filter modes, a
volume filter, perf_mip, perf_z and the secondary LOD bias are 0 in the eleven, and other values
panic until a program uses them. Bit 92, set in that sampler, is not carried: the manual's table
does not make clear which field it is.

Source: public: "RDNA 2", section 8.2.7, table 46 ("Image Sampler Definition"); observed: the
pixel program's code and its listing's root signature layout (root type `IMMEDIATE_SAMPLER`), the
root signature its pipeline is made with.
Used by: `tempo_shader::translate::{Translation, SAMPLER_SPACE}`, `tempo_gpu::sampler::host`.

## A sampler the code loads from the sampler heap is the host's heap sampler at the same index

A program whose root signature layout has the sampler heap (root kind 6) finds the heap's 32-bit
address in a user SGPR. The dither pixel program after the first screen moves it into `s10`, sets
`s11` to 0, and loads a sampler's four dwords with `s_load_dwordx4 s[8:11], s[10:11], s0` (a
dynamic descriptor load, docs/notes/shader-metadata.md), `s0` being its first root constant times
16; it samples with them. A sampler's descriptor is 128 bits, and each of the title's sampler heap
slots is 16 bytes (docs/notes/d3d12-descriptors.md), so the load reads the sampler at index
offset / 16 of the heap the title set.

The host's shaders can index the descriptor heap that is set (shader model 6.6,
`SamplerDescriptorHeap`) when the root signature has `SAMPLER_HEAP_DIRECTLY_INDEXED`. So the
translation keeps the index, (immediate offset + SGPR offset) / 16, in a variable at the load,
and samples with `SamplerDescriptorHeap[index]`; it reports that the program reads the heap, and
`gpu` sets a heap of its own whose slot `i` holds the host's sampler of the title's slot `i`. The
SGPRs of such a sampler are not values: any other read of them panics, and so does a load from
another base, an immediate offset not a multiple of 16, or a dynamic load of something else.

`gpu`'s heap holds the host's sampler of each slot of the title's shader-visible sampler heap
that the list set last (`SetDescriptorHeaps` unsets the heaps set before it), made from the
console's description the slot's descriptor stands for (docs/notes/d3d12-descriptors.md). It is
brought up to date when work that samples from it is recorded, comparing each slot's 16 bytes
with those it was made from; the host reads it when the run executes, so a slot that changes
after work of the same run read the heap, or a second sampler heap in one run, panics, as does
work that samples from the heap with none set. A slot the title never wrote keeps what it held.

Source: public: "RDNA 2", sections 7.2.1 (scalar memory addressing: base, immediate offset and
SOFFSET) and 8.2.7 (the image sampler is 128 bits); https://microsoft.github.io/DirectX-Specs/d3d/HLSL_SM_6_6_DynamicResources.html
(`SamplerDescriptorHeap`, `D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED`); observed:
the dither pixel program's code, its listing's root signature layout (`DX12_SAMPLER_HEAP_PTR` in
the user SGPR after its root constants), its records.
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-setdescriptorheaps
("All previously set heaps are unset by the call").
Used by: `tempo_shader::translate::{Translation, translate}`, `tempo_gpu::sampler::HeapSamplers`.

## A texture the code loads from the view heap is read at the host's slot the remap gives

A program whose root signature layout has the view heap (root kind 5) finds the heap's 32-bit
address in a user SGPR. The pixel program of the title's first mesh pipeline (`211211b9d629981a`)
reads a dword of its constant buffer, shifts it left by 5, and loads a texture's eight dwords
with `s_load_dwordx8 s[0:7], s[24:25], s0` (a dynamic descriptor load of a `Texture2D`,
docs/notes/shader-metadata.md), `s[24:25]` holding the heap's address and 0; it samples with them.
An image's descriptor is 256 bits, and each of the title's view heap slots is 32 bytes
(docs/notes/d3d12-descriptors.md), so the load reads the texture at index offset / 32 of the
title's heap.

The host's shaders can index the view heap that is set (shader model 6.6,
`ResourceDescriptorHeap`) when the root signature has `CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED`. But
the title's heap holds 1,245,184 slots, and the host makes a shader-visible view heap of at most
1,000,000 (on this machine, an RTX 4090: 1,000,001 refused), and the title's views reach slot
1,245,126 (docs/notes/d3d12-descriptors.md). So the translation keeps the index, (immediate
offset + SGPR offset) / 32, in a variable at the load, and at each use reads the host's slot from
a remap, a raw view in slot 1 of the host's heap whose 32-bit word `i` is the host's slot of the
title's slot `i` (0 for none), and reads the texture there: `ResourceDescriptorHeap[remap.Load(i
* 4)]`. Slot 0 of the host's heap is a null view; a word past the remap's view reads 0, as a raw
buffer view's out-of-bounds load does, and so the null view. It reports that the program reads
the heap. The SGPRs of such a texture are not values: any other read of them panics, and so does
a load from another base, an offset into a descriptor, or a dynamic load of anything but a
`Texture2D`'s eight dwords.

The remap's read costs little: a compute program at 1920 x 1080 doing nothing but 16 samples a
thread through `ResourceDescriptorHeap`, 1,000,000 views of 1,024 textures, took 1.4% to 2.3%
longer with the index read first from a remap of 1,245,184 words when the index is one per wave
(362 us without), and no measurable difference when each thread has its own (8.7 ms, noise of
3%); median of 40 dispatches, three runs.

Source: observed: the program's code and dynamic load records (`tempo translate`, its listing by
GDK `dxc -dumpbin`), the largest shader-visible view heap the host makes (a test creating heaps of
1,000,000 to 16,000,000), the host's timestamps around the compute program above (a local
benchmark); public:
https://microsoft.github.io/DirectX-Specs/d3d/HLSL_SM_6_6_DynamicResources.html,
https://learn.microsoft.com/en-us/windows/win32/direct3d12/hardware-support (a shader-visible
heap's size on resource binding tier 3), "RDNA 2", section 8.2.6 (an image's resource, eight
SGPRs).
Used by: `tempo_shader::translate::REMAP_SLOT`.

## A rectangle list's rectangles are completed by a geometry program

Two of the first screen's pipelines have primitive topology type 19, which is not one of the
host's (0 to 4): the console's rectangle list, whose primitives are three corners of a
screen-aligned rectangle the hardware draws whole. AMD's hardware draws a rectangle from three
vertices: Mesa's radeonsi draws its blits as one rectangle list primitive of 3 vertices whose
vertex shader puts vertex 0 at (x1, y1), 1 at (x1, y2) and 2 at (x2, y1), covering the
rectangle up to (x2, y2), the corner opposite the one between the other two.

The host draws such a pipeline as triangles, with a geometry program behind the translated
vertex program: it emits the three vertices, then finds the corner (the vertex that shares x
with one of the others and y with the other, all three with the same w), and emits the triangle
of the other two and the fourth corner, `a + b - corner` for the position and every output, in
the same winding as the first. Three vertices that are not such corners stay their triangle.
A vertex output that is not `float`, or a pixel input that is flat, panics: which vertex a
rectangle's flat values come from is not known. A draw of list topology 17, the rectangle list
the title sets with such a pipeline, is drawn as a triangle list.

Source: public: Mesa, `src/gallium/drivers/radeonsi/si_state_draw.cpp` (`si_draw_rectangle`:
`SI_PRIM_RECTANGLE_LIST`, a count of 3; `V_008958_DI_PT_RECTLIST`) and
`src/gallium/drivers/radeonsi/gfx/si_nir_lower_vs_inputs.c` (`load_vs_input_from_blit_sgpr`:
`sel_x1` for vertex ids 0 and 1, `sel_y1` for those other than 1), at
https://gitlab.freedesktop.org/mesa/mesa; observed: the topology type the title's pipelines
give, and their draws on the first screen. Each draws three vertices with list topology 17, and
they are three corners of a rectangle covering its target: (-1, 1), (-1, -1) and (1, -1) in one
pipeline's vertex buffer (already clip space), (0, 0), (0, 2160) and (3840, 2160) in the other's
(pixels of the 3840 x 2160 target, which its vertex program maps to clip space). Drawn as their
rectangles, the first overwrites every pixel of its target and the second, with the first left
out, writes every pixel of the display target (8294400 of 8294400 read back), where one triangle
would write half.
Used by: `tempo_shader::translate::rectangles`, `tempo_gpu::pipeline`.

## A mesh program's group is a host mesh shader's group, each of its threads an invocation

A mesh program (container kind 13, docs/notes/shader-container.md) runs in groups of 128 threads,
two waves of 64, and every one of the 6,685 the title binds before its first 3D frame does the
same: it finds its thread's index and its group's, computes a vertex and a primitive per thread,
has thread 0 ask for the group's counts of vertices and primitives with
`s_sendmsg sendmsg(MSG_GS_ALLOC_REQ)` (M0 = vertices | primitives << 12), waits at `s_barrier`, and
exports from each thread below the counts its primitive (`exp prim`, three vertex indices in one
dword) and its vertex (`exp pos0`, `exp paramN`). A group with nothing to draw asks for 1 and 1
and exports a primitive with bit 31 set.

The host's mesh shader has the same shape: `[numthreads(128, 1, 1)]`, `[outputtopology("triangle")]`
and output arrays of the program's maximum counts (docs/notes/shader-metadata.md), one invocation
per thread, `SV_GroupIndex` as the thread's index, the wave `index >> 6` and the lane
`index & 63`.

- **The registers the hardware gives.** The programs read s3 only as `s_bfe_u32 x, s3, 0x40018`,
  4 bits from bit 24: Mesa's `merged_wave_info`, whose bits 24 to 27 are the wave's index in its
  group. They read v5 only with `v_readfirstlane_b32` then a shift right by 7, as the group's
  index: Mesa reads a mesh group's index from the vertex id, set in the first invocation, with
  `read_first_invocation`. The translation sets `s3 = (index >> 6) << 24` and gives every
  invocation `v5 = group.x << 7` (`SV_GroupID`). A group of other than 128 threads panics.
- **The lane.** `v_mbcnt_lo_u32_b32 v, -1, s` then `v_mbcnt_hi_u32_b32 v, -1, v` count the bits of
  a full mask below the lane: the lane's index, the manual's own example. With S0 = -1, the low
  half counts `min(lane, 32)` and the high half `max(lane, 32) - 32`; any other mask, or either
  outside a mesh program, panics.
- **The counts.** M0's bits 0 to 9 are the vertices and 12 to 22 the primitives. HLSL's
  `SetMeshOutputCounts` may be called once and must dominate every write to the output arrays
  (DXC refuses otherwise: "Non-Dominating SetMeshOutputCounts call"), and only the first active
  thread's values count. The send is in thread 0's region of EXEC, which the other wave skips
  and the translation runs with EXEC empty, so every invocation computes M0, from values the
  program read from its first lane, and keeps it in `counts`. The host is not given those: a
  console program's counts come from one thread's request, and the call the host takes must
  come before every write, once, with the same values in every invocation, which a count
  computed inside the translated blocks cannot promise. So, as larp's translation does, the
  program starts with `SetMeshOutputCounts(vertices, primitives)` of its declared maxima, and
  each thread writes the primitive of its index as indices 0, 0, 0, a triangle of no area that
  the host does not draw, before anything else; a primitive the program exports overwrites it,
  and the vertices past the program's count are left unwritten, named by no primitive drawn.
  A program declaring more primitives than threads panics. A second send, a send in a loop,
  any other message, or an export before the send panics.
- **The barrier.** Nothing translated shares data between invocations (no LDS, no lane read
  but `v_readfirstlane_b32` of values every lane holds), and the order the barrier gives the
  send and the exports is the order of `SetMeshOutputCounts` and the writes, so `s_barrier` in a
  mesh program translates to nothing.
- **The exports.** Thread i writes vertex and primitive i, as Mesa's lowering of mesh shaders
  does (`invocation_index < count`), where EXEC holds the lane (`if (exec)`): a mesh program's
  exports may be under a partial EXEC, other programs' panic. `exp prim` (target 20, one channel)
  packs vertex index k at bit 10k, the edge flag at 9 + 10k and a null primitive at bit 31: it
  writes `tris[index] = (x & 0x1ff, (x >> 10) & 0x1ff, (x >> 20) & 0x1ff)`, or indices 0 for a
  null primitive (`x >> 31`). A thread writes its vertex only below the program's vertex count
  and its primitive only below its primitive count, whatever EXEC holds, as the console's do;
  and a primitive naming a vertex at or past the vertex count is written as indices 0, as
  larp's translation does (`emitIndices` of 0, 0, 0 for an index at or past its vertex
  maximum). `exp pos0` writes
  `verts[index].position` (`SV_Position`) for its enabled channels; `exp paramN` the `OSG1`
  element of the output record whose parameter is N, as for a vertex program (below). Another
  position (`pos1` on), or a parameter of 16-bit floats (the output records' packing,
  docs/notes/shader-metadata.md), panics.

Source: public: "RDNA 2", section 12.5.1 (message 9, "GS alloc req": M0[9:0] vertices,
M0[22:12] primitives), `V_MBCNT_LO_U32_B32`/`_HI_` (and its example `v_mbcnt_lo_u32_b32 v0, -1, 0`;
`v_mbcnt_hi_u32_b32 v0, -1, v0`), `S_BARRIER`, the EXP section (target 20, primitive); Mesa (MIT)
at commit 1b3cfd4035298bb141d8d14e4e45f34d1afb2ebd, https://gitlab.freedesktop.org/mesa/mesa:
`src/amd/common/nir/ac_nir_prerast_utils.c` (`ac_nir_pack_ngg_prim_exp_arg`: index k shifted by
10k before GFX12, the null primitive at bit 31), `src/amd/common/ac_shader_util.c`
(`ac_get_all_edge_flag_bits`, bits 9, 19, 29), `src/amd/common/nir/ac_nir_lower_intrinsics_to_args.c`
(`merged_wave_info` bits 24 to 27 as the wave's index), `src/amd/common/nir/ac_nir_lower_ngg_mesh.c`
(the workgroup index from `nir_load_vertex_id_zero_base`, read from the first invocation;
`emit_ms_outputs`); https://microsoft.github.io/DirectX-Specs/d3d/MeshShader.html
(`SetMeshOutputCounts`: once, dominating every write to the output arrays, the first active
thread's values; writes past the counts undefined); observed: larp
(GPL-3.0-or-later, https://github.com/larpcity/larp at d052297), `crates/larp-shader/src/emit/lower.rs`
(`mesh_prologue`: the counts are the declared maxima and each lane first writes its primitive as
indices 0) and its emitted DXIL for `57da390ce16ade12` (`larp translate` with `LARP_EMIT_DUMP`,
disassembled by `dxc -dumpbin`: `setMeshOutputCounts` of 128 and 128 first, then `emitIndices`
of 0, 0, 0); observed: the 6,685 mesh programs' listings (GDK
`dxc -dumpbin`), DXC 1.9.2602's error on a non-dominating call, and the first mesh program the
title draws with (`57da390ce16ade12`), translated and validated (`tempo translate`).
Used by: `tempo_shader::translate` (`Translator::new`, `send`, `mesh_export`, `finish`).

## Inputs and outputs keep the original signatures' semantics

A vertex program's `s_swappc_b64 s[4:5], s[4:5]` right after its header calls the vertex fetch:
the inputs' records give each input's VGPRs, and the translation reads them from the input
assembler under the `ISG1` element of the record's register, `v0` holding `SV_VertexID`. An
export to `pos0` writes `SV_Position`; to `paramN`, the `OSG1` element of the output record whose
parameter is N. A pixel program's `v_interp_p1_f32` then `v_interp_p2_f32` of attribute N
component C, with the barycentrics `v0` and `v1` and `m0` holding the primitive mask, is the input
record N's `ISG1` element's component C, interpolated at the pixel's centre with perspective;
`v_interp_mov_f32` of `p0` reads a flat input (`nointerpolation`; DXC gives an input without a
modifier the interpolation mode `linear`, with it `nointerpolation`). The pixel programs' colour
export sites are replaced by their `32_ABGR` sequence, which exports four 32-bit channels to
`SV_Target0`, so the host converts the colour to the render target's format.

A pixel program whose `SPI_PS_INPUT_ADDR` enables the position's x and y finds them in `v2` and
`v3` (docs/notes/shader-metadata.md); the translation reads them from its `SV_Position` input,
which then must be in its signature, as the bits of the floats `.x` and `.y`. The host's
`SV_Position.xy` is the pixel's centre; whether the console's is too is not observed, and the one
program that reads them truncates them to integers, which agree either way.

Two elements may share a register, each with its own components: the vertex program
89500ac8cdddac25's `OSG1` puts `TEXCOORD0` in register 0's x and y (mask 0x3) and `TEXCOORD1` in
its z and w (mask 0xc), and its `exp param0` writes all four components of that register (its code
decodes to `exp param0, v10, v11, v8, v9`). An exported or interpolated component is the element
whose mask holds it, at its place within the element; the translation gives each element its own
field (`o0` and `o0_2` for those two), declared at its own semantic, so DXC packs the signature
anew. A component no element holds is dropped; an element whose mask has a gap panics.

Colour exports are compacted: `exp mrtN` goes to the N-th render target the program writes,
counting in the order of their indices, not to `SV_TargetN`. The pixel program 610b13405a4e6eef
declares `SV_Target0`, `SV_Target2` and `SV_Target4` and exports to `mrt0`, `mrt1` and `mrt2`;
6b24a2c99ace6c7e declares `SV_Target0` and `SV_Target2` and exports to `mrt0` and `mrt1`; Mesa's RADV lowering does the same, giving each
colour output whose format is not `SPI_SHADER_ZERO` the next export target (`compacted_mrt_index`).
The translation takes the N-th `SV_Target` element in index order, and writes its own `tN` field.

Source: public: "RDNA 2", `V_INTERP_P1_F32`, `V_INTERP_P2_F32`, `V_INTERP_MOV_F32` (VSRC 2 is
P0), the EXP section (targets 0 to 7 MRT, 9 null, 12 to 15 position, 32 to 63 parameter);
observed: the eleven's code, metadata and signatures, 89500ac8cdddac25's signature and export, the
export targets' encodings against the listings, and DXC 1.9.2602's signatures for both kinds of input; public:
https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dx-graphics-hlsl-semantics
(`SV_Position` in a pixel shader: the pixel's centre, offset by 0.5),
https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/amd/common/nir/ac_nir_lower_ps_late.c
(`get_ps_color_export_target`, `emit_ps_color_export`); observed: the two programs' signatures and
exports.
Used by: `tempo_shader::translate`.

## Arithmetic whose HLSL differs is written out

`V_MUL_LEGACY_F32` gives 0 when either factor is 0, even times infinity or NaN.
`V_CVT_I32_F32` and `V_CVT_U32_F32` saturate out-of-range values and give 0 for NaN, where
HLSL's conversion is undefined. `V_MED3_F32` is the median, or the minimum of the three if one is NaN. The fused
multiply-adds (`V_FMA_F32`, `V_FMAC_F32`, `V_FMAAK_F32`) become HLSL `mad`, which DXC compiles to
DXIL's `FMad` (whether the host rounds the product is the host's), and `V_MAC_F32` a multiply then
an add. `V_RCP_F32`, `V_RSQ_F32`, `V_EXP_F32`
and `V_LOG_F32` (1 ULP) become `rcp`, `rsqrt`, `exp2` and `log2`, and `V_SQRT_F32` `sqrt`, whose
host precision is the host's. `V_COS_F32` takes its argument in turns, so it becomes
`cos(x * 2π)`. `V_TRUNC_F32` is `trunc`, and `V_RNDNE_F32` (to the nearest, halves to even)
`round`, which DXC compiles to DXIL's `Round_ne`. `V_MIN3_F32` and `V_MAX3_F32` are two `min` or
`max`. A float result's VOP3 output modifier multiplies it
(docs/notes/gfx10-isa.md); on any other result it panics.

Source: public: "RDNA 2", chapter 12's descriptions of those instructions; observed: DXC
1.9.2602 compiles `mad` to `dx.op.tertiary.f32(i32 46, ...)`, `FMad`, and the Windows SDK's DXC
(10.0.26100) `round` to `dx.op.unary.f32(i32 26, ...)`, `Round_ne`.
Used by: `tempo_shader::translate`.

## A region only the group's first thread enters is that thread's own branch, with no meeting inside

A console wave64 compute program on a host of 32-lane waves runs each console wave as two host
waves. Where the console's code counts on the wave running in step (an LDS write that another
lane of the wave reads later, a first-lane read), the two meet at a group barrier, which every
thread of the group must reach: none can stand in the region of a per-lane branch, which only
some threads run. A region that both reads and writes LDS was therefore walked by every thread,
EXEC a guard on each instruction. The tile classification programs
(`CS_CalcRasterClassificationListCounts`, `eae3498e6553afa8`, its variants `4e9b58cc637d9272` and
`67353810417f6c19`; `WriteRasterClassificationResults`, `b8f3f7979d6bbc50`), in groups of 1024
threads (sixteen console waves), walked so a prefix sum of 25 x 16 steps that only thread 0 runs,
at about seven group barriers a step.

Those regions are entered by `v_cmp_eq_u32 vcc, 0, v0` (v0 the thread's id in x as the hardware
loads it, docs/notes/shader-metadata.md; the group 1024 x 1 x 1), `s_and_saveexec_b64 s[n:n+1],
vcc`, and `s_cbranch_execz` past the region. EXEC there holds at most lane 0 of the group's first
wave, which is that wave's only lane in the region: `v_readfirstlane_b32` reads its value whether
or not it is in EXEC (lane 0 when EXEC is empty, docs/notes/gfx10-isa.md), and its LDS accesses
come one after another in the order of the code. The group's other waves have no lane in EXEC and
skip the region; the first wave's other lanes run only its scalar code.

So the translation takes such a region as a branch of the host thread that is the group's first
thread (the per-lane branch of the structure): its first-lane reads are the thread's own values,
and its LDS accesses have no meeting inside. The group meets before the region and after it, at
the blocks every thread runs, so that what the thread writes there is seen by the reads that
follow, as on the console. A region counts when:

- every lane that may enter one of its blocks has id 0 in each dimension of the group that has
  more than one thread: what holds there implies the result of a compare of that id with 0;
- none of its blocks holds the program's own `s_barrier`;
- nothing after it sees a scalar register (EXEC, VCC and M0 included) or SCC that it wrote: no
  read outside it, and no join after it that takes from it another value than the way around it
  brings. On the console the region's scalar code runs for the whole first wave, whose other
  lanes skip it here.

Other cross-lane code in such a region (a lane read, a mask read as a number, a ballot) is
refused there as before, and the program is translated in its other forms.

In `b8f3f7979d6bbc50` the compare is at 0x274 (v0 is not written before 0xf38); its regions are
0x288 to 0xf2c (400 `ds_write2_b32` clearing the LDS) and 0xfc0 to 0x1054 (the prefix sum: `ds_read`,
`v_readfirstlane_b32`, `ds_write`, with `s_load` and `buffer_load`), each followed by `s_barrier`.
The scalars they write (s0 to s3, s6 to s11, SCC) are written again before any read after them
(0x1060, 0x1070, 0x1098, the compare at 0x1108). With both regions the first thread's, the four
programs translate without their early-outs (`ir::without_early_outs`) where they took every
skip out before, with 5 LDS meetings instead of 404.

In the gameplay census (19,050 programs) 36 compute programs have such a region and 18 translate
otherwise: the four above; `CS_DrawBatch` (`f8f50ab85e7b10bb`, its region 0x3e2c to 0x3e5c reads
a count from LDS, adds it to a buffer and writes the old value back) as it is, where it took its
skips out; five programs of 64 threads (`39998898c90889b2`, `c042a10ed3428758`,
`d89ff746914b8cf7`, `e5d3e62bd4dfc1fb`, `fcd8b294ee41c57f`) as they are, in place of a form
widened to 64 lanes; and eight whose first-lane reads in the region were the host wave's first
lane and are now the thread's own (`1372e2d51663b33d`, `339d476c267c03c7`, `5c85d508f4659843`,
`80e25fa666764942`, `c85cb6bc1cd8e2ad`, `d697ebf7e762100b`, and the local-wave forms of
`6832a9da15c2e584` and `6b82bc7d22016cb5`). All 36 validate and make pipelines.

Source: public: "RDNA 2", section 3.3 (EXEC), the descriptions of `S_AND_SAVEEXEC_B64`,
`S_CBRANCH_EXECZ` and `V_READFIRSTLANE_B32`, section 3.12.2 (the thread ids in v0 to v2);
observed: the four programs' listings (`tempo shader-info --disasm`), and their translations
(`tempo translate --list`, the regions listed as "first thread alone").
Used by: `tempo_shader::emit::lower` (`first_thread_regions`, `lds_meetings`,
`Lower::first_thread`).
