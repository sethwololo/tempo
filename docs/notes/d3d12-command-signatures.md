# Command signatures

## The title makes five command signatures of one argument each, with no root signature

A function at +0x2479466.. fills five `D3D12_COMMAND_SIGNATURE_DESC` (stride, argument count 1, a
pointer to one 16-byte `D3D12_INDIRECT_ARGUMENT_DESC`, node mask 0) and calls the device's table
entry at +0x148 (slot 41, `CreateCommandSignature` as on the PC) with a null root signature and the
IID {C36A797C-EC80-4F0A-8985-A7B2475082D1} (`IID_ID3D12CommandSignature` in the Windows SDK's
`d3d12.h`), read at +0x61e0678. A negative HRESULT goes to the title's error path.

| Stride | Argument type |
|---|---|
| 16 | 0 `DRAW` |
| 20 | 1 `DRAW_INDEXED` |
| 12 | 105, a type the PC does not have, with the word after the type 0 |
| 12 | 2 `DISPATCH` |
| 12 | 10 `DISPATCH_MESH` |

What type 105 does is not known yet; its stride is that of the three thread-group counts of a
`DISPATCH`.

On the PC the root signature may be null when the only command is a draw or dispatch.

Source: observed: the title disassembled at +0x2479466..+0x2479646, the IID read from the file,
the calls logged by `tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-createcommandsignature,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_command_signature_desc,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_indirect_argument_type.
Used by: `tempo_gpu::signature::CreateCommandSignature`.

## An indirect dispatch's record can ask for more groups than the PC runs in a dimension

The PC runs at most 65,535 thread groups in each dimension of a dispatch
(`D3D12_CS_DISPATCH_MAX_THREAD_GROUPS_PER_DIMENSION`); the title's compute passes that the card
counts for (one group for each tile or pixel block of the render size, all in x) are not held to
it. In diagnostics runs at an output of 3840x2160 with the title's own upscaler (a render size of
2560x1440), standing still in daylight, the largest count in x of a record
executed as the title made it was 58,320, in every report of three runs; no record executed as made
passed 65,535 there. VODKA gives the same 58,320 for `IndirectApplyDiffusionInScattering` at that
render size, about 130,000 at 3840x2160, and 65,536 at any size for
`TrailMapBlitBlurCombineFade_indirect`, which did not run in that scene.

Source: measured 2026-12-18, three runs of a diagnostics build (the report line "indirect records
executed as made that asked more than 65,535 groups in a dimension"); public:
https://learn.microsoft.com/en-us/windows/win32/direct3d12/constants (the limit),
https://github.com/skuza-oss/vodka/pull/4224 (the programs and their counts).
Used by: `tempo_gpu::indirect::OVER`, `SPLIT`.
