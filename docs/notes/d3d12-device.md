# The console's D3D12 device

## The title creates its device once, right after showing its window, asking for ID3D12Device11

At +0x2478440 the title registers its window class, creates its window and calls `ShowWindow`
with the window and a byte from a global (+0xa943954). If the window was created, it then calls
`d3d12_xs!D3D12XboxCreateDevice` (call at +0x24785b7) with four arguments:

- `rcx` = 0: no adapter.
- `rdx` = a 0x50-byte description on the stack (rsp+0x1b0), zeroed first, then written:

  | Offset | Value |
  |---|---|
  | +0x00 | 0x20004 (u32) |
  | +0x08 | 0x100000 (u32) |
  | +0x20 | a byte from a global (+0xa943957), zero-extended to u32 |
  | +0x24 | a byte from a global (+0xa943958), zero-extended to u32 |
  | +0x28 | 1 (u32) |
  | +0x3c | 0x20 (u32) |

  Every other byte of the 0x50 is zero.
- `r8` = an IID in the executable's `.rdata` (+0x61e0638), bytes
  `44 c3 05 54 57 d4 4e 44 b4 dd 23 66 e4 5a ee 39`: {5405C344-D457-444E-B4DD-2366E45AEE39},
  which is `IID_ID3D12Device11` in the Windows SDK's `d3d12.h`.
- `r9` = a global (+0x75df048) that receives the device.

The HRESULT goes to a function at +0x4e9b660 with it as its only argument; if it is negative the title
jumps to +0x24787a9.

Source: observed: the title disassembled at +0x2478440..+0x24785c7 (capstone, `local/tools/disx.py`),
the IID's bytes read from the file; `tempo run` traps at this call
(`d3d12_xs!D3D12XboxCreateDevice, called from <exe>+0x24785bc`); public: the
Windows SDK header `um/d3d12.h` (`DEFINE_GUID(IID_ID3D12Device11, 0x5405c344, ...)`).
Used by: `tempo_gpu::device::D3D12XboxCreateDevice`.

## Right after creating the device the title asks for the custom heap properties of heap types 1, 2 and 3, and discards them

The title copies the device into several globals, then calls its table entry at +0xd0 three
times with `rcx` = a 20-byte buffer on the stack (rsp+0xd0), `rdx` = the device, `r8` = 1 and
`r9` = 1, 2, 3: the shape of a C function returning a structure through a hidden pointer, then
`(device, nodeMask, heapType)`. Heap types 1, 2 and 3 are `D3D12_HEAP_TYPE_DEFAULT`, `UPLOAD` and
`READBACK`. Nothing reads the buffer between the calls; after the third the title writes a
16-byte command queue description over it and calls the entry at +0x40 with it.

`GetCustomHeapProperties(nodeMask, heapType)` returns the custom heap properties equivalent to a
non-custom heap type, "based on the adapter's architectural properties"; `Type` is always
`D3D12_HEAP_TYPE_CUSTOM`.

Source: observed: the title disassembled at +0x24786ef..+0x247878a, the trap at its first call
(`ID3D12Device::GetCustomHeapProperties, called from <exe>+0x2478713`); public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-getcustomheapproperties(uint_d3d12_heap_type),
`D3D12_HEAP_TYPE` in the Windows SDK's `um/d3d12.h`.
Used by: `tempo_gpu::device::GetCustomHeapProperties`, which answers with the host device's
properties: the question is about the adapter, and the host adapter is the one there is.

## The title's inline view code tests the byte at device +0x18 and calls the table when it is nonzero

Before its first constant buffer view (+0x2479239..+0x247927a) the title reads its device pointer,
compares the byte at +0x18 of the device with 0 and, when it is 0, writes the 16 bytes
0x0010000000000000, 0x0002403c00000000 at the destination handle itself; otherwise it calls the
device's table entry at +0x88 (slot 17, `CreateConstantBufferView` as on the PC) with a zeroed
16-byte description and the handle. With `gpu`'s device the call is made: the byte is nonzero.

Source: observed: the title disassembled at +0x2479229..+0x2479280, the trap at the call
(`ID3D12Device::CreateConstantBufferView, called from <exe>+0x2479280`).
Used by: `tempo_gpu::device::Device` (`out_of_line`), so that every view goes through `gpu`
(docs/notes/d3d12-descriptors.md).

## DRED's history of a command list holds its last 15360 operations

Under `TEMPO_D3D12_DEBUG` the host device records DRED's auto-breadcrumbs, their contexts (the
marks `SetMarker` puts on a list) and page faults, and a panic after the device is removed logs,
for each list the GPU had not finished, the operations around the last one it finished.
`D3D12_AUTO_BREADCRUMB_NODE1` gives a list's `BreadcrumbCount` and `pCommandHistory` but does not
say how many operations the history holds. In a removal's report a list of 59866 operations had
its last one (a barrier that closes the run) at index 13785 of the history, which is 59865 modulo
15360, and the entries past 15360 were zeros: the history is a ring of the last 15360 operations,
operation `i` at `i % 15360`.

Source: public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_auto_breadcrumb_node1,
https://learn.microsoft.com/en-us/windows/win32/direct3d12/use-dred; observed: the report of a
removal in a local log of a `tempo run` under `TEMPO_D3D12_DEBUG=1` (2026-12-08).
Used by: `tempo_gpu::device::{RING, report_removal}`.

## Under Aftermath the driver writes a crash dump of the removed device, naming the faulting instruction

NVIDIA's Nsight Aftermath library makes the driver write a GPU crash dump when a device is removed:
the device's state, a page fault's address, the shaders that were running, the warps that faulted
with the program counter of the instruction, and the last event markers of the lists. Its D3D12
use is, in order: `GFSDK_Aftermath_EnableGpuCrashDumps` before any device is made (a callback gets
the dump; with `DeferDebugInfoCallbacks` another gets the debug information only of the shaders a
dump names), `GFSDK_Aftermath_DX12_Initialize` with the device just made and its feature flags
(event markers 0x1, resource tracking 0x2, shader debug information 0x8, shader error reporting
0x10), `GFSDK_Aftermath_DX12_CreateContextHandle` with a list while it records, and
`GFSDK_Aftermath_SetEventMarker` with a handle and bytes it copies. The removal is seen before the
driver has written the dump, so the process waits until `GFSDK_Aftermath_GetCrashDumpStatus` gives
4 (finished) or 2 (failed). A device under the debug layer is refused
(`GFSDK_Aftermath_Result_FAIL_D3DDebugLayerNotCompatible`), so the two do not go together. On
drivers from R530 the markers need no Nsight monitor running; the host's is 621.40.
`nv-aftermath-format`, given the directory with the DXIL of the programs and the debug information
the callback wrote, maps a faulting instruction to a line of DXIL, or of HLSL when the DXIL carries
its debug information and source (`dxc -Zi -Qembed_debug`).

Measured with the title (2026-12-08): the hang past the start of 3D rendering is a page fault
(`Error_DMA_PageFault`, engine reset) in the one mesh program, `57da390ce16ade12`, at the same
program counter in every run (0x3840), at a load of its root shader resource view (HLSL line 467 of
its translation); the fault is a read at address 0 in some runs and an out-of-range address in
others.

Source: public: the Nsight Aftermath SDK 2026.3 (NVIDIA, its `Readme.md` and headers,
https://developer.nvidia.com/nsight-aftermath), shipped with Nsight Graphics 2026.4.1;
measured: crash dumps of `tempo run` under `TEMPO_D3D12_DEBUG=aftermath`, read with
`nv-aftermath-format` (local).
Used by: `tempo_gpu::aftermath`, `tempo_gpu::device::{debug_layer, wait_for_dump}`,
`tempo_gpu::record::Recorder::mark`, `tempo_gpu::translation`,
`tempo_shader::dxc::Dxc::compile_with_debug_info`.
