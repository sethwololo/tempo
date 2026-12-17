# Pipelines

## The title's builder DLL creates 53 compute pipelines from DXIL programs, with no extended descriptions

After its root signature (docs/notes/d3d12-root-signatures.md), `XboxBvhBuilder.dll` fills a
`D3D12_COMPUTE_PIPELINE_STATE_DESC` (+0xc480..+0xc4e1): the root signature, the program's bytes
and length, node mask, cached pipeline and flags zero. It calls the device's table entry at +0x1f0
(slot 62) with (that description, 0, null, the IID {765A30F3-F624-4C6F-A828-ACE948622445}
(`IID_ID3D12PipelineState` in the Windows SDK's `d3d12.h`), an out pointer), then, with a name,
the pipeline's entry at +0x30 (`SetName`, as on the PC). A negative HRESULT goes to an error path.

In our run it made 53 pipelines, all with the same root signature. Every program was a DXBC
container (magic `DXBC`) of nine parts: `SFI0`, `ISG1`, `OSG1`, `PSV0`, `RTS0`, `STAT`, `ILDN`,
`HASH`, `DXIL`: DXIL, with no part holding machine code for the console's GPU. The first two
were 5136 and 7876 bytes.

Source: observed: the DLL disassembled at +0xc480..+0xc51b, the IID read from the file, the calls
and the programs' part names logged by `tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_compute_pipeline_state_desc.
Used by: `tempo_gpu::pipeline::CreateConsoleComputePipelineState`, which keeps the root signature and the
program for their translation (phase 4).

## The title creates six graphics pipelines from a description stream of PC subobjects

A function around +0x2479a3f builds a stream of 688 bytes on its stack (with the helper at
+0x86f090) and calls the device's table entry at +0x2b0 (slot 86) with (device, a
`D3D12_PIPELINE_STATE_STREAM_DESC` {688, the stream}, the IID {765A30F3-F624-4C6F-A828-ACE948622445}
(`IID_ID3D12PipelineState`), an out pointer). The stream is the PC's: each subobject is its type
(a u32), then its value at the value's alignment, the whole padded to 8 bytes, as
`CD3DX12_PIPELINE_STATE_STREAM_SUBOBJECT` is `alignas(void*)` in the SDK's `d3dx12`. The first
stream, dumped by a temporary build of `tempo run`, holds in order:

| Offset | Type | Value |
|---|---|---|
| 0x000 | 0 root signature | a root signature of ours |
| 0x010 | 1 VS | 0x3e0 bytes at +0x688e13c of the title's image |
| 0x028 | 2 PS | 0x3c4 bytes at +0x688fc6f |
| 0x040, 0x058, 0x070 | 3 DS, 4 HS, 5 GS | none |
| 0x088 | 8 blend | no blending, write mask 0xf |
| 0x1d8 | 9 sample mask | 0xffffffff |
| 0x1e0 | 10 rasterizer | solid, no culling, front counter-clockwise |
| 0x210 | 21 depth stencil 1 | no depth or stencil test |
| 0x250 | 17 sample description | 1 sample, quality 0 |
| 0x260 | 12 input layout | none (no elements); a `D3D12_INPUT_LAYOUT_DESC` |
| 0x278 | 14 primitive topology type | 3, triangles |
| 0x280 | 15 render target formats | one, 0x1c `R8G8B8A8_UNORM` |
| 0x2a8 | 16 depth stencil format | 0, none |

Both programs are DXBC containers with the parts SFI0, ISG1, OSG1, PSV0, HASH, DXIL, PRIV. In our
run the title makes six such pipelines, two each for render target formats 26, 28 and 29.

Source: observed: the title disassembled at +0x2479a3f..+0x2479a8d, the stream and the logged
calls of `tempo run`, the programs read from the file; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device2-createpipelinestate,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_pipeline_state_subobject_type,
https://github.com/microsoft/DirectX-Headers/blob/main/include/directx/d3dx12_pipeline_state_stream.h.
Used by: `tempo_gpu::pipeline::{CreatePipelineState, Graphics}`.

## The title makes compute pipelines back from ones it serialized, keeping them in a table by key

A function at +0x2480050 looks a key up in a hash table and, when found, writes the root signature
it is given into the entry at +0x18 and calls the device's table entry at +0x218 (slot 67) with
the device, the entry's +0x18, the IID of `ID3D12PipelineState` (read at +0x61e06b8) and an out
pointer on the stack; the HRESULT goes to the error path at +0x4e9b660 and a failure returns no
pipeline.

At the entry's +0x18 is the root signature, then four (address, size) pairs of bytes. In our run
the title made 42 pipelines this way, each group right after a root signature of its own (1320
and 1296 bytes), with sizes in this order: 28, 20, 320 to 1024, 152 to 472. The third is the
largest and a multiple of 64 in every pipeline seen; that it holds the program's instructions is
not observed yet.

Source: observed: the title disassembled at +0x2480050..+0x24800f7, the calls logged by `tempo run`.
Used by: `tempo_gpu::pipeline::LoadComputePipelineState`, which refuses it (below).

## Graphics pipelines come back from serialized ones the same way, with seven pairs of blocks

The graphics pipelines come back the same way through the entry at +0x1c8 (slot 57), called at
+0x2477578 with the root signature written at the description's +0, the IID read at +0x61e06b8
and the HRESULT to +0x4e9b660. After the root signature come sixteen (address, size) pairs: two,
then seven pairs of pairs, of which only the first two were filled in our run's one pipeline
(sizes 388, 188, then 768, 208 and 320, 752).

Source: observed: the title disassembled at +0x2477500..+0x247758b, the call logged by `tempo run`.
Used by: `tempo_gpu::pipeline::LoadGraphicsPipelineState`, which refuses it (below).

## The title derives graphics pipelines from others, replacing parts of their state

The device's entry at +0x1b8 (slot 55) is called at +0x247a5c2 with the device, a pipeline of
ours (the base the title keeps in a cache entry, at the entry's +0x40 shifted right by 1), a count,
an array of changes on the stack, an IID read at +0x61e06b8 (the `ID3D12PipelineState` one, as
for the other pipelines) and an out pointer; the HRESULT goes to +0x4e9b660. The function
(+0x2479f40) first looks for a pipeline already derived with the same state and returns it if
found.

Each change is 0x14c bytes, as the stride of its index shows (`imul ..., 0x14c`): a 4-byte type
and 328 bytes of state, the size of a `D3D12_BLEND_DESC`, the largest of the PC structures the
title fills there. The title writes four types:

- 1, eleven 4-byte fields at +4..+0x2c: the shape of a `D3D12_RASTERIZER_DESC`.
- 0, three 4-byte fields, a 4-byte field, two bytes, then 32 bytes at +0x18: the shape of a
  `D3D12_DEPTH_STENCIL_DESC` (depth enable, write mask, function, stencil enable, the two stencil
  masks, the front and back faces).
- 5, written right after a type 0 when a flag of the title's state is set: 16 zero bytes, two
  bytes and a 4-byte zero, 22 bytes in all, a structure of the console's own.
- 2, two 4-byte fields then eight entries 0x28 bytes apart from +0xc: the shape of a
  `D3D12_BLEND_DESC`.

In our run the title derived 41,545 pipelines through this entry in its first four seconds,
replacing the blend state (17,784), the depth-stencil and blend states (15,840), the depth-stencil
state (7,920), or the rasterizer and blend states (1); type 5 was not passed.

Source: observed: the title disassembled at +0x2479f40..+0x247a5f0, the calls logged by
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_blend_desc,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_rasterizer_desc,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_depth_stencil_desc.
Used by: `tempo_gpu::pipeline::{DeriveGraphicsPipelineState, ChangeDesc, Change, Derived}`.

## A serialized pipeline's programs are another build than its programs' containers

For nine of the programs the title binds before its first screen, the instructions it passes to
the serialized entries (+0x1c8, +0x218) begin with the same 24 bytes as the native code in the
program's container (below), and differ after them. In the vertex program whose container calls
another piece of code at its offset 0x18 (`s_swappc_b64`, see the program's listing), the
serialized instructions have no call there: they load the vertex's inputs themselves. Their
metadata is a block of 48 to 312 bytes of another shape than the container's.

Source: observed: the blocks of the serialized pipelines dumped by a temporary build of
`tempo run`, compared with the containers the same programs have when the title creates them from
them (below), and with the containers' listings by the console compiler's `-dumpbin`.
Used by: `tempo_gpu::pipeline::refuse`.

## When the serialized entries fail, the title creates the same pipelines from its programs' containers

With both serialized entries returning `E_NOTIMPL` and no pipeline, the title goes on and creates
its pipelines through `CreatePipelineState` (slot 86) and `CreateConsoleComputePipelineState` (slot 62)
instead: in a 40-second run, 58,011 and 2,742 calls. The six pipelines it binds in its first six
seconds then have as programs the eleven containers (vertex, pixel and compute) that Darner's
run binds on the way to the same screen: the 16 bytes of each container's `HASH`
part are the same. Their streams carry input layouts with elements, and some carry a program as a
subobject of type 24 (see the last fact).

So the title has no need for the serialized form, and its containers, whose parts are public,
are the one input of the translation.

Source: observed: `tempo run` with the refusal, a temporary log of each pipeline's programs and of
the first `SetPipelineState` of each pipeline executed; Darner v2026.12.03.02-9's census of the
same screen (`DARNER_SHADER_SAVE`, 2026-12-04; its programs kept in `local/`).
Used by: `tempo_gpu::pipeline::{LoadComputePipelineState, LoadGraphicsPipelineState, refuse}`.

## An input layout's elements are the PC's `D3D12_INPUT_ELEMENT_DESC`

The stream's type 12 is a `D3D12_INPUT_LAYOUT_DESC`, a pointer and a count, and each element is a
semantic name (a NUL-terminated string), its index, a format, an input slot, a byte offset, a
classification (0 per vertex, 1 per instance) and an instance step rate. `gpu` copies them out
of the title's memory when the pipeline is made.

Source: public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_input_layout_desc,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_input_element_desc;
observed: the title's streams in the run above.
Used by: `tempo_gpu::pipeline::{input_layout, InputElement}`.

## Stream type 24 is a mesh program

The title's streams give a program as a subobject of type 24, which on the PC is the
amplification program (`D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_AS = 24`, `MS = 25`): in the title's
numbering it is the mesh program. The first such program in our run is a DXBC container whose
`PSV0` part gives shader stage 13, `PSVShaderKind::Mesh`: the stage byte is the first after the 24 bytes of
`PSVRuntimeInfo0`, which follow the part's 4-byte runtime-info size (52 there).

Source: observed: the program's bytes written by a temporary build of `tempo run`; public:
https://github.com/microsoft/DirectXShaderCompiler/blob/main/include/dxc/DxilContainer/DxilPipelineStateValidation.h
(`PSVRuntimeInfo0`, `PSVRuntimeInfo1::ShaderStage`, `PSVShaderKind`),
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_pipeline_state_subobject_type,
the Windows SDK's `um/d3d12.h`.
Used by: `tempo_gpu::pipeline::{stage, STAGES}`.

The host's pipeline of such a stream has the translated mesh program as subobject 25 (`MS`),
with the pixel program if there is one, and neither an input layout nor a vertex program: a
mesh pipeline has no input assembler. The title's streams with a mesh program have no vertex
program; one with both, with an input layout of any element, or with the rectangle list's
topology, panics. The root signature's parameters are visible to the mesh program as
`D3D12_SHADER_VISIBILITY_MESH`. The first one the title binds pairs the mesh program
`57da390ce16ade12` with the pixel program `211211b9d629981a`, whose translation does not reach
its end yet (it loads a texture from the resource heap); a temporary build of `tempo run` that
leaves the pixel program out has the host take the pipeline, in 185 ms with the mesh program's
translation. The title's topology type there is 3, triangles.

Source: public: https://microsoft.github.io/DirectX-Specs/d3d/MeshShader.html (a mesh pipeline
replaces the input assembler and the vertex stages), `D3D12_SHADER_VISIBILITY_MESH` in the
Windows SDK's `um/d3d12.h`; observed: the run that binds it (the temporary build above, the
pipeline logged as the host's).
Used by: `tempo_gpu::pipeline::graphics`.

## No pipeline that draws into the console's 16-bit depth-stencil format has a depth bias

Of the 86,067 graphics streams the title creates in a run that reaches its world (the list kept
between runs, read back whole), 55,308 name the depth format 20 (32-bit float with stencil),
12,449 the format 55 (`D16_UNORM`), 1,059 the console's 118 (16-bit depth with stencil), 141 the
format 40 and 17,110 none. The 1,059 of format 118 all have a rasterizer state with a depth bias
of 0, a slope-scaled bias of 0 and a clamp of 0. The shadow maps are the `D16_UNORM` ones: their
constant bias is 0 too, with seven pairs of slope-scaled bias and clamp (0.9 to 2.3, 0.0011 to
0.0038), 1,250 pipelines each. A constant bias is only given with float depth (4,491 of format
20 and 6 of format 40 with a bias of 1 and a slope of 1, three more one of a kind).

The host holds format 118 in 24 bits (`resource::pc_format`), where D3D12 would add a constant
bias in steps of 2^-24 and not the console's 2^-16; `D16_UNORM` is 16 bits on both. With no
constant bias on format 118, nothing is to be scaled: the title's rasterizer state passes to the
host as it is.

Source: observed: the kept list of a run of 2026-12-16, its records' subobjects 10 (rasterizer)
and 16 (depth format) counted; public:
https://learn.microsoft.com/en-us/windows/win32/direct3d11/d3d10-graphics-programming-guide-output-merger-stage-depth-bias
(the bias a UNORM depth buffer of n bits adds is the constant times 2^-n).
Used by: `tempo_gpu::pipeline::host::GraphicsState` (no scaling of the depth bias, which Clancy
87084ed has for format 118).
