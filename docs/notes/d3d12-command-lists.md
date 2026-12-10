# The console's command allocators and command lists

## The title's first allocator is a direct one: CreateCommandAllocator(0), asking for ID3D12CommandAllocator

After its queues and fences the title calls the device's table entry at +0x48 with `rcx` = the
device, `rdx` = 0, `r8` = an IID in `.rdata` (+0x61e0658, {6102DEE4-AF59-4B09-B999-B44D73F09B24},
`IID_ID3D12CommandAllocator` in the Windows SDK's `d3d12.h`) and `r9` = a stack local that
receives the allocator; a negative HRESULT hits an `int3`. The allocator is then passed to the
device's entry at +0x248 with a 16-byte description, to create a command list.

`CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE type, REFIID, void**)`; type 0 is
`D3D12_COMMAND_LIST_TYPE_DIRECT`. An allocator is the memory a command list records into.

Source: observed: the title disassembled at +0x2478b12..+0x2478b71, the IID read from the file,
the trap at the call (`ID3D12Device::CreateCommandAllocator, called from <exe>+0x2478b30`);
public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-createcommandallocator.
Used by: `tempo_gpu::allocator::CreateCommandAllocator`. The title's lists are recorded into our
own command stream and run on host lists at submission (architecture, pattern "Command buffer"),
so a title allocator has no host allocator behind it.

## The title creates its first command list through the device's entry at +0x248, from that allocator, with no initial pipeline state

The call (+0x2478b71) passes `rcx` = the device, `rdx` = 16 bytes copied from `.rdata` to the
stack (four u32: 0, 2, 1, 0), `r8` = the allocator, `r9` = 0, then on the stack an IID in
`.rdata` (+0x61e0668, {C3827890-4024-474C-98CF-645B51DC4874}) and a stack local that receives the
list; a negative HRESULT hits an `int3`. The first word is the list type (0, direct, as the
allocator's) and the third the node mask, as in `CreateCommandList`. The IID is not one of the
Windows SDK's: the SDK's `IID_ID3D12GraphicsCommandList6` shares its first field (c3827890) but
not the rest.

The title then calls the list's entries at +0x420 (`edx` = 0x700000, `r8` = `r9` = 0, on the stack
0xffffffffff00) and +0x418 (`edx` = 0xc3c0, `r8` = 0x80020000, `r9` = 0, the same on the stack),
then +0x48 with no arguments, whose negative HRESULT hits an `int3`.

`CreateCommandList(nodeMask, type, allocator, initialState, riid, void**)` creates a list that
records into the allocator; `Close` "indicates that recording to the command list has finished".

Source: observed: the title disassembled at +0x2478b35..+0x2478bd4, the description and IID read
from the file (+0x615c190: `00000000 02000000 01000000 00000000`); public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-createcommandlist,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-close,
the Windows SDK's `um/d3d12.h`.
Used by: `tempo_gpu::list::CreateConsoleCommandList`.

## Before closing it the title records two calls on the list that return nothing, with four arguments each

The calls through the list's entries at +0x420 and +0x418 (slots 132 and 131) go straight
through the table, with no inline path before them. Each passes `rcx` = the list, a 32-bit word in
`edx`, a 32-bit word in `r8d`, a zeroed `r9` and a 64-bit word at `[rsp+0x20]`, the fifth argument
slot of the x64 calling convention: (0x700000, 0, 0, 0xffffffffff00) for +0x420, then (0xc3c0,
0x80020000, 0, 0xffffffffff00) for +0x418. The title reads nothing they return: the next
instruction reloads `rcx`. Only the entry at +0x48 (slot 9, `Close`) has its `eax` tested.

Source: observed: the title disassembled at +0x2478b7c..+0x2478bd4; public:
https://learn.microsoft.com/en-us/cpp/build/x64-calling-convention ("the x64 calling convention
passes the first four arguments to a function in registers"; "any parameters beyond the first
four must be stored on the stack after the shadow store").
Used by: `tempo_gpu::command::Cmd`, `tempo_gpu::list`, which record both calls with their
arguments as given.

## The title also creates lists asking for ID3D12GraphicsCommandList, and closes each at once

A helper at +0x17f6cf0 builds a 16-byte description on the stack (the list type from `edx`, then
6, 1, 0), and calls the device's entry at +0x248 as above, with no initial pipeline state, the IID
in `.rdata` at +0x61ecfa0 ({5B160D0F-AC1B-4185-8BA8-B3AE42A5A455}, `IID_ID3D12GraphicsCommandList`
in the Windows SDK's `d3d12.h`) and a stack local for the list. On success it calls the list's
entry at +0x48 (slot 9, `Close`), as for the first list. Its caller (+0x17f6c42) stores each list
into an array, one every 16 bytes; every list comes from the allocator in `r8` (from
`[rsp+0x28]`), which the caller releases through its entry at +0x10 after the loop. In the
run, after its first list the title makes four allocators of type 2 and a list on each, then an
allocator of type 0 for this helper's lists.

Source: observed: the title disassembled at +0x17f6c35..+0x17f6d65, the IID found in the file, the
run's log (allocators and lists of types 0 and 2) and its panic on this IID.
Used by: `tempo_gpu::list::CreateConsoleCommandList`, which hands out the same list for either IID.

## The title gives each allocator a function of its own for command memory

Code at +0x1884ee..+0x1884fe calls an allocator's table entry at +0x48 (slot 9, after the PC's
`Reset` at slot 8) with the allocator, the address of a function of the title's at +0x555df10 and
a pointer of its own as a third argument. That function takes seven arguments: it reads a power
of two from its fifth (an alignment, at least 16 bytes), allocates from its fourth (a size) and
returns the memory, keeping it in the object passed as the seventh: the shape of a callback the
allocator calls when it needs memory for the commands it records.

`gpu` records the title's lists into its own stream, so it keeps the function and its context
and never calls it.

Source: observed: the title disassembled at +0x1884b0..+0x188523 and +0x555df10..+0x555df6a, the
call logged by `tempo run`.
Used by: `tempo_gpu::allocator::SetAllocationCallback`.

## The title resets a list onto an allocator before recording, with no initial state

A function at +0x2474cc0 calls a list's table entry at +0x458 with the list, an allocator, 0 and
0 (`r8d` and `r9d` cleared); the HRESULT goes to the error path at +0x4e9b660. The first such
call in our run came on a list the title had created and not closed. The PC's `Reset` takes a list, an allocator and an
initial pipeline state; the call has one more argument.

`gpu` starts a new recording into that allocator. A list still holding commands it never closed
panics, since they would be lost.

Source: observed: the title disassembled at +0x2474cc0..+0x2474cdd, its run past the call under
`tempo run`; public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-reset.
Used by: `tempo_gpu::list::{ResetWithFlags, reset}`.

## The title sets its two descriptor heaps on a list right after the reset

A function at +0x4e4ca80, given a list wrapper, calls the list's table entry at +0x100 with the
list, 2 and an array of two heaps read from globals (+0x75e7390 and +0x75e73d8). The PC's
`SetDescriptorHeaps` takes a count and an array of heaps, at most one of
each shader-visible type.

`gpu` records the heaps, after checking each is a heap of ours.

Source: observed: the title disassembled at +0x4e4ca80..+0x4e4caf9, its run past the call under
`tempo run`; public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-setdescriptorheaps.
Used by: `tempo_gpu::list::SetDescriptorHeaps`, `tempo_gpu::command::Cmd::SetDescriptorHeaps`.

## The title writes values to its memory from a list once the work before is done

A function at +0x4ed4670 takes an address from +0x4ed46d0 (given an index the list wrapper keeps)
and calls the list's table entry at +0x238 with the list, the address, a 32-bit value, 0 and 0.
Code at +0x2482b16..+0x2482b31 calls the entry at +0x240 with the list, a base plus an index
times 8, then 0, 0 and 1. The PC's closest call is `WriteBufferImmediate`, which writes 32-bit
values once the work before them reaches a given point.

`gpu` records both with their arguments as given: the address, whether the value is 8 bytes, the
value and the last two words. What the last word 1 of the 8-byte write asks for is not observed
yet.

Source: observed: the title disassembled at +0x4ed4670..+0x4ed46b1 and +0x2482b00..+0x2482b37, its
run past the calls under `tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist2-writebufferimmediate.
Used by: `tempo_gpu::list::{WriteValue32, WriteValue64, write}`,
`tempo_gpu::command::Write`.

## The title makes a list wait for a value in its memory

A function at +0x2484ad0 calls the list's table entry at +0x250 with the list, an address from
its arguments, the constant 7, a value from its arguments, and 1 as a fifth argument on the stack.
7 is `D3D12_COMPARISON_FUNC_GREATER_EQUAL` in the PC's comparison functions, which run from 1 (never)
to 8 (always). The PC has no wait inside a list; its queues wait on fences between lists.

`gpu` records the wait with its arguments as given: the address, the comparison, the reference
and the last word. What the last word 1 asks for is not observed yet.

Lists run when they are submitted, on the submitting thread (docs/notes/d3d12-queues.md). Until
the 3D rendering every wait was met when its turn came; then one waited for 326 at an address that
held 325, a value another thread or another queue's work writes later. So a wait not met keeps
reading the value (every 50 µs) until it is, which holds up the submitting thread as the console's
queue would be held up. One still not met after 10 s would never be (its writer comes after it on
the same thread, or never), and panics with the value.

Source: observed: the title disassembled at +0x2484ad0..+0x2484b1a, its run past the call under
`tempo run`, the panic of the wait not met (`Wait { comparison: 7, reference: 326, .. }: the value
there is 0x145`); public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_comparison_func.
Used by: `tempo_gpu::list::{WaitForValue64, wait}`, `tempo_gpu::command::Wait`,
`tempo_gpu::execute` (`check`).

## The title calls list methods past those of the interface it asks for

A function at +0x320e0 calls the list's table entry at +0x490 (slot 146) with the list, a u32
count and an address of its own (`[rsi+0x1b1a0]` and `rsi+0xa0`). The interface the title asks
for when it creates lists has 146 methods, so the title's lists answer more. On the PC the next
interface, `ID3D12GraphicsCommandList7`, adds one method, `Barrier`, which takes a count of barrier
groups and the groups.

`gpu`'s table goes on past the interface asked for, so these calls trap by name.

Source: observed: the title disassembled at +0x320e0..+0x3212f, its run to the call under
`tempo run` (a jump to 0x2d before the table went on); public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist7-barrier.
Used by: `tempo_gpu::list::LIST`.

## The title's barriers are the PC's enhanced barriers

The first call at slot 146 (`Barrier`, above) passes one group of type 1 (texture) with one
barrier, which read in the PC's layouts (`D3D12_BARRIER_GROUP`, `D3D12_TEXTURE_BARRIER`) is
consistent throughout: sync 0x1000 to 0x40 (`ALL_SHADING` to `RENDER_TARGET`), access 0x10 to
0x8 (`UNORDERED_ACCESS` to `RENDER_TARGET`), layout 3 to 2 (`UNORDERED_ACCESS` to
`RENDER_TARGET`), a resource of ours, subresource index 0xffffffff (all of them) and no flags. The
title's next call on the list clears a render target.

`gpu` records the groups, copied, each texture or buffer barrier's resource checked to be ours.
Until drawing they have no work to order.

Source: observed: the barrier logged by `tempo run`, the trap at `ClearRenderTargetView` after it;
public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_texture_barrier,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_barrier_subresource_range,
values from the `windows` crate's `D3D12_BARRIER_*` constants (generated from the public metadata).
Used by: `tempo_gpu::barrier`, `tempo_gpu::list::Barrier`, `tempo_gpu::command::Cmd::Barrier`.

## The title declares each texture's layout from the one it made it with, and presents from layout 31

In a 25-second run (3,103 submissions, every barrier logged with its resource), each texture
barrier's layout before is the layout after of the texture's previous barrier, and the first is
the layout the texture was made with: the committed display targets, made in 3
(`UNORDERED_ACCESS`), start with 3 to 2 (`RENDER_TARGET`); placed textures, made with -1
(`UNDEFINED`), start with -1 to 2 or 4 and flag 1 (`D3D12_TEXTURE_BARRIER_FLAG_DISCARD`). Every
barrier names all subresources (0xffffffff).

Each frame the title moves the image it then presents from 2 to 31 (sync `RENDER_TARGET` to
`NONE`, access `RENDER_TARGET` to `NO_ACCESS`) after its last draw into it, and from 31 to 2
before its first draw into it in a later frame. 31 is not one of the PC's layouts, which end at
30 (`VIDEO_QUEUE_COMMON`). The title moves into 31 only the image it presents, right after its
last draw into it, so `gpu` takes 31 as the layout an image is presented in; the frames it then
presents match the oracle's (the earlier base's first-screen check, 2026-12-06). On the PC
`D3D12_BARRIER_LAYOUT_PRESENT` is an alias of `COMMON`, "the required layout for Presentation",
and a texture in `COMMON` with no outstanding work "MAY be accessed in an ExecuteCommandLists
command stream without a Barrier" as a shader resource or a copy's source or destination.

`gpu` passes the title's layouts to the host as they are, 31 as `COMMON`, keeps each host
texture's layout, and panics when a barrier's layout before is neither `UNDEFINED` nor the one
kept. Buffers have no host copies yet: until they do, a buffer barrier orders no host work and is
not recorded (one group of two, in the run above).

Later, past the first screen, the title names part of a texture: a 2048 x 2048 render target of 12
mips (`R8G8B8A8_UNORM_SRGB`) goes from -1 to 2 with flag 1 for its first mip alone, the range
(first mip 0, 1 mip, slice 0, 1 slice, plane 0, 1 plane). So `gpu` keeps a layout for each
subresource, in D3D12's order (mip, then slice, then plane), moves those the range names (every one
for index 0xffffffff, the one indexed when the range names no mips), and passes the range to the
host as given. A view asks the layout of the subresources its description names (its mip or
mips, its slices, its plane; every subresource without a description), and a clear, a draw or a
table's view panics while those are in different layouts or not in the layout it needs; a copy
or a fill asks the whole texture's. A range past the texture's subresources panics.

The title then draws into that mip 0 while its other 11 mips are in `UNORDERED_ACCESS`, and its
view heap holds a shader resource view of all 12 meanwhile. The heap's views are made for every
descriptor, whatever a program reads (docs/notes/d3d12-descriptors.md), so such a view is made
without asking its layout as one; it is only not filled from memory.

Source: observed: the barriers of the run, logged by a temporary build of `tempo run`
(2026-12-06), the panic naming the first barrier on one mip and the panics of the views of
mixed mips after it (2026-12-08); public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_barrier_subresource_range
(a range of no mips names a subresource by index, 0xffffffff all of them),
https://learn.microsoft.com/en-us/windows/win32/direct3d12/subresources (the order of
subresources),
https://microsoft.github.io/DirectX-Specs/d3d/D3D12EnhancedBarriers.html (`D3D12_BARRIER_LAYOUT`,
"Layout Access Operations"), the `windows` crate's `D3D12_BARRIER_LAYOUT_*` constants, the view
descriptions' members
(https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_shader_resource_view_desc
and its render target, depth-stencil and unordered access counterparts).
Used by: `tempo_gpu::hosted` (`Texture::{layout, layout_in, one_layout_in, transition}`, `Span`,
`subresources`, the view spans), `tempo_gpu::record`, `tempo_gpu::table`.

## The title clears render targets whole

Code at +0x50a628f..+0x50a62de calls the list's table entry at +0x1a0 with the list, a descriptor
handle, the address of four floats, 0 and a null on the stack: the PC's `ClearRenderTargetView`
(handle, colour, rectangle count, rectangles), clearing the whole view. In our run the descriptor
holds a render target view of ours.

`gpu` records the view the descriptor holds and the colour; until drawing, the clear has no
target on the host to fill.

Source: observed: the title disassembled at +0x50a628a..+0x50a62e4, its run past the call under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-clearrendertargetview.
Used by: `tempo_gpu::list::ClearRenderTargetView`, `tempo_gpu::command::Cmd::ClearRenderTarget`.

## The title clears depth stencils whole, depth, stencil or both

As its 3D rendering begins, code at +0x50a6461..+0x50a64ad calls the list's table entry at +0x198
with the list, a descriptor handle, flags made of two bytes (the first plus twice the second), a
float in `xmm3`, a byte on the stack, then 0 and a null: the PC's `ClearDepthStencilView` (handle,
`D3D12_CLEAR_FLAGS`, depth, stencil, rectangle count, rectangles), whose flags are 1 for depth and
2 for stencil, clearing the whole view.

`gpu` records the view the descriptor holds, the flags, the depth and the stencil. The host clears
the view in the depth-stencil write layout (`D3D12_BARRIER_LAYOUT_DEPTH_STENCIL_WRITE`), and the
target then counts as written by GPU work (docs/notes/gpu-memory.md). Other flags, rectangles, a
descriptor that is not a depth-stencil view, or another layout, panic.

Source: observed: the title disassembled at +0x50a6461..+0x50a64b3, the trap at the call
(`ID3D12GraphicsCommandList::ClearDepthStencilView, called from <exe>+0x50a64b3`),
its run past the call under `tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-cleardepthstencilview,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_clear_flags.
Used by: `tempo_gpu::list::ClearDepthStencilView`, `tempo_gpu::command::Cmd::ClearDepthStencil`,
`tempo_gpu::record`.

## The title sets the primitive topology through the table when its packet does not fit

Code at +0x32570..+0x325ba maps a topology of its own (6 and 0x13 become 4) and, when the list's
put pointer is below its limit, writes a two-word packet there itself; otherwise it calls the
list's table entry at +0xa0 (slot 20, `IASetPrimitiveTopology` as on the PC) with the topology.
Our lists' put pointer and limit are 0 (above), so the call is always made.

`gpu` records the topology as given.

Source: observed: the title disassembled at +0x32570..+0x325c0, its run past the call under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-iasetprimitivetopology.
Used by: `tempo_gpu::list::IASetPrimitiveTopology`, `tempo_gpu::command::Cmd::PrimitiveTopology`.

## The title sets a shading rate with its combiners

Code at +0x32624..+0x3263e calls the list's table entry at +0x3f0 (slot 126) with the list, a rate
from its state and the address of two words on its stack: the PC's
`ID3D12GraphicsCommandList5::RSSetShadingRate(D3D12_SHADING_RATE, const D3D12_SHADING_RATE_COMBINER*)`,
a base rate and two combiners.

`gpu` records the rate and the combiners as given.

Source: observed: the title disassembled at +0x32624..+0x3263e, its run past the call under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist5-rssetshadingrate.
Used by: `tempo_gpu::list::RSSetShadingRate`, `tempo_gpu::command::Cmd::ShadingRate`.

## The title sets the pipeline, then the graphics root signature

Code at +0x327a2..+0x327bc calls the list's table entry at +0xc8 (slot 25, `SetPipelineState` as
on the PC) with a pipeline of ours when the list's put pointer is at its limit, and right after,
at +0x327bc..+0x327cb, another entry with a root signature.

`gpu` records the pipeline, after checking it is one of ours. The second call is the list's entry
at +0x110 (slot 34) with a root signature of ours, the PC's `SetGraphicsRootSignature`; `gpu`
records it after the same check.

Source: observed: the title disassembled at +0x327a2..+0x327cb, its run past both calls under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-setpipelinestate,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-setgraphicsrootsignature.
Used by: `tempo_gpu::list::{SetPipelineState, SetGraphicsRootSignature}`, `tempo_gpu::pipeline::check`,
`tempo_gpu::command::Cmd::{PipelineState, GraphicsRootSignature}`.

## The title sets whether pixel shaders order the depth test

Code at +0x327f3..+0x3281a takes bit 6 of the byte at +0x55 of an object of its draw state (0 when
there is none) and, when it differs from the value it last set, calls the list's table entry at
+0x258 (slot 75), a console-only method, with the list and that bit as a `BOOL`. `gpu` names
the method `ForceDepthOrder` (docs/notes/console-method-tables.md); that the flag makes the depth test of later
draws run when their pixel shaders say (before, after, or both) instead of when the hardware
picks: pending.

`gpu` records the flag as given; a value other than 0 or 1 panics.

Source: observed: the title disassembled at +0x327f3..+0x3281a, its run past the call under
`tempo run`; the flag's meaning: pending.
Used by: `tempo_gpu::list::ForceDepthOrder`,
`tempo_gpu::command::Cmd::ForceDepthOrder`.

## The title sets its index buffer, 16- or 32-bit

Code at +0x32826..+0x328b8 builds a `D3D12_INDEX_BUFFER_VIEW` on its stack from an index buffer of
its draw state: the buffer's GPU address, a count times an element size of 2 or 4 bytes, and
format 0x2a (`R32_UINT`) for 4 bytes, 0x39 (`R16_UINT`) otherwise. When the list's put pointer is
below its limit it writes a packet there itself; otherwise it calls the list's table entry at
+0x178 (slot 47) with the list and the view's address, or with 0 when the state has no index
buffer. The argument is the PC's `IASetIndexBuffer`'s, which the PC has at slot 43: slot 47 is
the console's position for it (docs/notes/console-method-tables.md).

`gpu` records the view as given, or none for 0; a format other than those two panics.

Source: observed: the title disassembled at +0x32826..+0x328be, its run past the call under
`tempo run`; public: the view and the formats,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_index_buffer_view,
https://learn.microsoft.com/en-us/windows/win32/api/dxgiformat/ne-dxgiformat-dxgi_format.
Used by: `tempo_gpu::list::IASetIndexBuffer`, `tempo_gpu::command::{Cmd::IndexBuffer, IndexBuffer}`.

## The title sets its vertex buffers from slot 0, one view for each buffer its state has

Right after the index buffer, when its draw state has vertex buffers, code at +0x328be..+0x3293b
builds one `D3D12_VERTEX_BUFFER_VIEW` (16 bytes) on its stack for each buffer present among the
state's: the buffer's GPU address plus an offset, its element count times its element size less
that offset, and a stride. When the list's put pointer is below its limit it writes a packet
there itself; otherwise it calls the list's table entry at +0x180 (slot 48) with the list, start
slot 0, the number of views and their address. The arguments are the PC's `IASetVertexBuffers`'s;
the PC has that method at slot 44, so slot 48, right after the console's `IASetIndexBuffer`, is
the console's position for it (docs/notes/console-method-tables.md).

`gpu` records the views as given, or none for a null array; slots past the 32 input slots panic.

Source: observed: the title disassembled at +0x328be..+0x32966, its run past the call under
`tempo run`; public: the view, the method and the slot count,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_vertex_buffer_view,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-iasetvertexbuffers.
Used by: `tempo_gpu::list::IASetVertexBuffers`, `tempo_gpu::command::{Cmd::VertexBuffers, VertexBuffer}`.

## The title sets the stencil reference

Code at +0x32966..+0x3299b, when its draw state's stencil reference changed, writes a packet with
it into the list's memory when the put pointer is below its limit, and otherwise calls the list's
table entry at +0xc0 (slot 24, `OMSetStencilRef` as on the PC) with the list and the reference.

`gpu` records the reference as given.

Source: observed: the title disassembled at +0x32966..+0x329a1, its run past the call under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-omsetstencilref.
Used by: `tempo_gpu::list::OMSetStencilRef`, `tempo_gpu::command::Cmd::StencilRef`.

## The title sets a sample mask for each pixel of a quad

Code at +0x329a1..+0x329e3, when a 64-bit value of its draw state differs from the one it last
set, calls the table entry at +0x470 (slot 142, a console-only method) of the list it keeps in
that state with the value. `gpu` names the method `SetSampleMask64` (docs/notes/console-method-tables.md); that the
value is the samples later draws write, 16 bits for each of the four pixels of a 2x2 quad, in
place of the pipeline's sample mask until the next `SetPipelineState`: pending.

`gpu` records the mask as given.

Source: observed: the title disassembled at +0x329a1..+0x329e9, its run past the call under
`tempo run`; the value's meaning: pending.
Used by: `tempo_gpu::list::SetSampleMask64`, `tempo_gpu::command::Cmd::SampleMask`.

## The title sets the blend factor

Code at +0x329e9..+0x32a11, when its draw state's blend factor changed, calls the list's table
entry at +0xb8 (slot 23, `OMSetBlendFactor` as on the PC) with the list and the address of the
four floats in its state, then keeps a copy of them as the factor last set.

`gpu` records the four floats, or none for a null pointer (all ones on the PC).

Source: observed: the title disassembled at +0x329e9..+0x32a15, its run past the call under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-omsetblendfactor.
Used by: `tempo_gpu::list::OMSetBlendFactor`, `tempo_gpu::command::Cmd::BlendFactor`.

## The title sets its render targets, each by its own handle, and a depth-stencil

Code at +0x332e1..+0x33311, when its draw state's targets changed, calls the table entry at
+0x190 (slot 50) of the list it keeps in that state with the list, a count, the address of that
many descriptor handles on its stack, 0, and the address of one more handle: the arguments of the
PC's `OMSetRenderTargets` (count, render target handles, whether the first handle starts a range,
depth-stencil handle), each target by its own handle. The PC has that method at slot 46: slot 50
is the console's position for it (docs/notes/console-method-tables.md).

`gpu` records the views the descriptors hold, render targets and a depth-stencil (or none for a
null pointer). More than eight targets, a range, or a descriptor of another kind panics.

Source: observed: the title disassembled at +0x332e1..+0x33317, its run past the call under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-omsetrendertargets.
Used by: `tempo_gpu::list::OMSetRenderTargets`, `tempo_gpu::command::Cmd::RenderTargets`.

## The title sets depth bounds through a console method

Code at +0x33325..+0x33390 takes two floats from its draw state (or from a constant pair when the
state's pipeline has no depth bounds) and, when they differ from those it last set, calls the
list's table entry at +0x230 (slot 70), a console-only method, with the list and the two floats
as its second and third arguments. `gpu` names the method `SetDepthBounds` (docs/notes/console-method-tables.md)
and takes the floats as the PC's `ID3D12GraphicsCommandList1::OMSetDepthBounds(Min, Max)` does:
the title draws them from its pipelines' depth bounds.

`gpu` records the two floats as given.

Source: observed: the title disassembled at +0x33325..+0x33396, its run past the call under
`tempo run`; public, the PC method's meaning:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist1-omsetdepthbounds.
Used by: `tempo_gpu::list::SetDepthBounds`, `tempo_gpu::command::Cmd::DepthBounds`.

## The title sets one scissor rectangle and one viewport

Code at +0x33396..+0x33403 builds one rectangle on its stack, its draw state's rectangle clamped
to the viewport's, and calls the list's table entry at +0xb0 (slot 22, `RSSetScissorRects` as on
the PC) with the list, 1 and the rectangle's address. Right after, at +0x33419..+0x33431, it calls
the entry at +0xa8 (slot 21, `RSSetViewports` as on the PC) with the list, 1 and the address of the
24-byte viewport in its state.

`gpu` records the rectangles and viewports as given; more than 16 of either panics.

Source: observed: the title disassembled at +0x33396..+0x33437, its run past both calls under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-rssetscissorrects,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-rssetviewports,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_viewport.
Used by: `tempo_gpu::list::{RSSetScissorRects, RSSetViewports}`,
`tempo_gpu::command::Cmd::{ScissorRects, Viewports}`.

## The title sets root shader resource and unordered access views by address

Code at +0x322e9..+0x32335 loops over a run of its draw state's root parameters: for each, when
the list's put pointer is at its limit, it calls the list's table entry at +0x160 (slot 44) with
the list, the parameter's index (a first index plus the loop's count) and a 64-bit GPU address from
its state; otherwise it writes a packet itself. Code at +0x3238e..+0x3242f does the same through
the entry at +0x170 (slot 46). The arguments are those of the PC's
`SetGraphicsRootShaderResourceView` and `SetGraphicsRootUnorderedAccessView` (root parameter
index, buffer GPU address), which the PC has at slots 40 and 42: slots 44 and 46 are the
console's positions for them (docs/notes/console-method-tables.md).

`gpu` records the index and address as given.

Source: observed: the title disassembled at +0x322e9..+0x3242f, its run past the first call under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-setgraphicsrootshaderresourceview,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-setgraphicsrootunorderedaccessview.
Used by: `tempo_gpu::list::{SetGraphicsRootShaderResourceView, SetGraphicsRootUnorderedAccessView}`,
`tempo_gpu::command::{Cmd::GraphicsRootView, RootView}`.

## The title sets descriptor tables by the GPU handle of their first descriptor

Code at +0x32175..+0x32210 loops over its draw state's root parameters; for a table whose
descriptors it has (or has just copied, through +0x2484aa0 and +0x4d9efc0, to a place whose GPU
handle is that offset plus a base it keeps at +0x75e73b0), when the list's put pointer is at its
limit, it calls the list's table entry at +0x120 (slot 36) with the list, the parameter's index
(a byte of its state) and that 64-bit handle; otherwise it writes a packet itself. The arguments
are those of the PC's `SetGraphicsRootDescriptorTable` (root parameter index, base descriptor's
GPU handle), which the PC has at slot 32: slot 36 is the console's position for it, as slot 34
is for `SetGraphicsRootSignature` (PC 30) (docs/notes/console-method-tables.md).

`gpu` records the index and handle as given; a GPU handle is the descriptor's address in its heap's
memory (`GetGPUDescriptorHandleForHeapStart`, docs/notes/d3d12-descriptors.md). A null handle
panics.

Source: observed: the title disassembled at +0x32175..+0x32210, its run past the call under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-setgraphicsrootdescriptortable.
Used by: `tempo_gpu::list::SetGraphicsRootDescriptorTable`, `tempo_gpu::command::Cmd::GraphicsRootTable`.

## The title's first draw is a non-indexed one

Code at +0xbfed4..+0xbff03, when the list's put pointer is at its limit, calls the list's table
entry at +0x60 (slot 12, `DrawInstanced` as on the PC) with the list, three counts from its
registers and 0 on the stack: vertices per instance, instances, first vertex, and first instance
0. It is the first draw of the run.

`gpu` records the four numbers as given, and runs the draw on the host as given (below).

Source: observed: the title disassembled at +0xbfed4..+0xbff06, its run past the call under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-drawinstanced.
Used by: `tempo_gpu::list::DrawInstanced`, `tempo_gpu::command::{Cmd::Draw, Draw}`.

## The title sets compute root arguments through the table and dispatches

Code at +0x248c338..+0x248c600 sets a compute pipeline (slot 25, +0x248c33b), then, when the root
signature it caches at `[r13+0x118]` changed, calls the list's entry at +0x108 (slot 33) with it;
then, for its root parameters, the entries at +0x118 (slot 35) with an index and a 64-bit handle,
+0x158 (slot 43) and +0x168 (slot 45) with an index and an address, and +0x138 (slot 39) with an
index, a count, the address of its values (`rsi+0x475a0`) and 0 on the stack. Those are the
arguments of the PC's `SetComputeRootSignature`, `SetComputeRootDescriptorTable`,
`SetComputeRootShaderResourceView`, `SetComputeRootUnorderedAccessView` and
`SetComputeRoot32BitConstants(RootParameterIndex, Num32BitValuesToSet, pSrcData,
DestOffsetIn32BitValues)`, four slots past the PC's (29, 31, 39, 41, 35), as the graphics ones are
(above). Code at +0x32461..+0x3246c calls +0x140 (slot 40) with the same arguments, the PC's
`SetGraphicsRoot32BitConstants` (36).

A function at +0x56a20, called at +0x1236cd with the list and three counts, ends in the list's
entry at +0x70 (slot 14, `Dispatch(ThreadGroupCountX, ThreadGroupCountY, ThreadGroupCountZ)` as on
the PC).

`gpu` records each root argument with the pipe it is for, graphics or compute, the constants
copied when they are set (the title's values are its own memory, free to change after the call),
and the dispatch as given, which runs on the host (below).

Source: observed: the title disassembled at +0x248c338..+0x248c621, +0x3244a..+0x32472 and
+0x56a20..+0x56b2b, its run past each call under `tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-setcomputerootsignature,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-setcomputeroot32bitconstants,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-dispatch;
the slots, docs/notes/console-method-tables.md.
Used by: `tempo_gpu::list::{SetComputeRootSignature, SetComputeRootDescriptorTable,
SetComputeRootShaderResourceView, SetComputeRootUnorderedAccessView, SetComputeRoot32BitConstants,
SetGraphicsRoot32BitConstants, Dispatch}`, `tempo_gpu::command::{Cmd, Pipe}`.

## The title dispatches mesh programs through slot 129

A function at +0x555e640, called at +0x325b653 with the list's owner and a count (a count of its
own, at least 1, times the low 15 bits of a dword of its state), ends by jumping to the list's
entry at +0x408 (slot 129) with the list, that count, 1 and 1, after its pipeline with a mesh
program is set (docs/notes/translation.md). Those are the arguments of the PC's
`DispatchMesh(ThreadGroupCountX, ThreadGroupCountY, ThreadGroupCountZ)`, which dispatches the
mesh programs of the pipeline set; the PC has it in `ID3D12GraphicsCommandList6`, the interface
the title asks for (docs/notes/console-method-tables.md).

`gpu` records the counts as given. On the host the dispatch runs with the graphics state a draw
has (below) but for the input assembler, which a mesh pipeline has none of: no topology, vertex
or index buffers are set. A mesh dispatch with a pipeline that is not a mesh one, or a draw with
one that is, panics; so do counts past the host's limits, 65535 groups in a dimension or 2^22 in
all.

Source: observed: the title disassembled at +0x325b62f..+0x325b658 and +0x555e640..+0x555e799,
its run past the call under `tempo run` with the host's mesh pipeline of 57da390ce16ade12 and
211211b9d629981a set; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist6-dispatchmesh,
https://microsoft.github.io/DirectX-Specs/d3d/MeshShader.html (DispatchMesh's limits).
Used by: `tempo_gpu::list::DispatchMesh`, `tempo_gpu::command::Cmd::DispatchMesh`,
`tempo_gpu::record::Recorder::set_draw`.

## The title marks a batch of three or more clears through slot 101

Code at +0x50a6233..+0x50a6670 clears a set of render targets (slot 52, `ClearRenderTargetView`,
once per target) and a depth-stencil. When there are three clears or more it first calls the
list's entry at +0x328 (slot 101) with the list, 2 and 1, and after them with the list, 2 and 0.
The PC has no method that takes these arguments. `gpu` names it `MarkClearBatch`
(docs/notes/console-method-tables.md). What it changes is not known (pending); `gpu` records
nothing for it, so the clears run as they would without it, and arguments other than 2 and 0 or
1 panic.

Source: observed: the title disassembled at +0x50a6233..+0x50a6670, its run past the call under
`tempo run`; what the mark changes: pending.
Used by: `tempo_gpu::list::MarkClearBatch`.

## The title copies between buffers once the work before is done

Past the first screen, after A is pressed, code at +0x4f4600 calls the list's slot 15, the PC's
`CopyBufferRegion(pDstBuffer, DstOffset, pSrcBuffer, SrcOffset, NumBytes)`, the slot after
`Dispatch` as on the PC. In a run it copied 0x44 bytes, once, between two buffers of the title's.

A copy on a list happens after the work recorded before it and before the work after. Our GPU work
writes no buffer of the title's (a root unordered access view panics, and a table's must be a
texture's), so every buffer's bytes are in the title's memory: `gpu` records the copy with its two
addresses and makes it there when the list runs, in order between its runs of GPU work as a
value write is (above). A resource that is not a buffer, or a range past one's end,
panics. The GPU's copies of the memory see the bytes as they see the CPU's writes, through the
blocks the copy dirtied (docs/notes/gpu-memory.md).

Source: observed: the trap naming the slot and its caller, and the copy's arguments, in local logs
of `tempo run`s of the title; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-copybufferregion.
Used by: `tempo_gpu::list::CopyBufferRegion`, `tempo_gpu::command::{Cmd, BufferCopy}`,
`tempo_gpu::execute::memory`.

## The title copies memory to memory on a list through a console method

Code at +0x979666..+0x9796a0 calls the list's slot 62 (+0x1f0) with an address the title keeps
(+0x50 of its object), the GPU address of a resource of its own (+0x30, through +0x4ecc8f0), a
32-bit size (+0x24) and 0. `gpu` takes it as a copy of that many bytes from the second address to
the first, flags 0, and records it as a buffer copy (above): a GPU address is the title's memory at
that address. Flags, a null address or no bytes panic.

Source: observed: the title disassembled at +0x979650..+0x9796a0, the trap naming the slot and
its caller in a local log of a `tempo run`; the order of the arguments and the meaning of the
last: pending.
Used by: `tempo_gpu::list::CopyMemory`.

## The title copies BC3 blocks a compute program wrote into a texture through slot 85

After the compute program that writes BC3 blocks (`bf579e354dab795c`, docs/notes/translation.md),
code at +0x4f4982..+0x4f49b7 calls the list's slot 85 (+0x2a8) with the list, a location, 0, 0, 0,
a location, a pointer and 0: the PC's `CopyTextureRegion(pDst, DstX, DstY, DstZ, pSrc, pSrcBox)`
and one argument more. Each location reads as the PC's `D3D12_TEXTURE_COPY_LOCATION`: a resource
of ours, type 0 (`SUBRESOURCE_INDEX`), the index 16 bytes in. In a run the title made 21 such
copies, each of one whole subresource, with no box (the pointer null) and the last argument 0: a
512 x 512 `R32G32B32A32_UINT` texture of 10 mips into a 2048 x 2048 `BC3_UNORM_SRGB` texture of 12,
mip i into mip i, then the last two mips from two 1 x 1 textures; and the same from a 64 x 64
texture into a 256 x 256 one of 9 mips. One texel of four 32-bit words is one 4 x 4 block of BC3.

The PC's `CopyTextureRegion` copies between a block-compressed format and an integer format of its
block's width ("Format Conversion using Direct3D 10.1": BC2, BC3 and BC5 with
`R32G32B32A32_UINT`/`_SINT`; BC1 and BC4 with `R16G16B16A16_UINT`/`_SINT` and `R32G32_UINT`/`_SINT`),
"copies between prestructured-typed textures and block-compressed textures of the same bit
widths". The table predates BC6H and BC7, whose blocks are 16 bytes as BC2's, BC3's and BC5's
are; `gpu` puts them with those, as the title copies a 64 x 64 `R32G32B32A32_UINT` texture into
a 256 x 256 `BC7_UNORM_SRGB` one of 9 mips.
`gpu` names slot 85 `CopyTextureRegion2` (docs/notes/console-method-tables.md) and records the
copy of a subresource into a subresource; on the host it is the PC's copy between the two host
textures, after which the destination counts as written by GPU work. A place other than (0, 0, 0),
a box, a location of another type or past its texture's subresources, formats the PC does not
copy between, or the last argument other than 0, panics; so does a source GPU work has not
written (its fill from the title's memory is not made for a copy), or a texture in a layout the
PC does not copy in (source `COMMON`, `GENERIC_READ` or `COPY_SOURCE`, destination `COMMON` or
`COPY_DEST`). What the last argument does: pending.

Source: observed: the title disassembled at +0x4f4982..+0x4f49be; the arguments of the 21 calls
logged by a temporary build of `tempo run` (2026-12-08); the run past them; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-copytextureregion
("CopyTextureRegion can reinterpret the resource data between a few format types"),
https://learn.microsoft.com/en-us/windows/win32/direct3d10/d3d10-graphics-programming-guide-resources-block-compression
("Format Conversion Using Direct3D 10.1", its table of bit widths),
https://learn.microsoft.com/en-us/windows/win32/direct3d11/bc7-format and
https://learn.microsoft.com/en-us/windows/win32/direct3d11/bc6h-format (16-byte blocks); the
panic naming the BC7 copy (2026-12-08);
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_texture_copy_location.
Used by: `tempo_gpu::list::{CopyTextureRegion2, texture_copy, copyable}`,
`tempo_gpu::command::{Cmd::CopyTexture, TextureCopy}`, `tempo_gpu::record::Recorder::copy_texture`.

## The title draws indexed

Code at +0x2748be..+0x2748d8 calls the list's entry at +0x68 (slot 13, `DrawIndexedInstanced` as on
the PC) with indices per instance, 1 instance, the first index, a base vertex and first instance 0.

`gpu` records the five numbers as given; indexed draws are not run on the host yet.

Source: observed: the title disassembled at +0x2748be..+0x2748db, its run past the call under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-drawindexedinstanced.
Used by: `tempo_gpu::list::DrawIndexedInstanced`, `tempo_gpu::command::{Cmd::DrawIndexed, DrawIndexed}`.

## The title resets its allocators

Code at +0x4e9b575..+0x4e9b580 calls an allocator's entry at +0x40 (slot 8, `Reset` as on the PC,
"indicates to re-use the memory that is associated with the command allocator") and passes the
HRESULT to its check at +0x4e9b660. It does so once its frames run, before recording each frame's
lists again.

`gpu`'s lists keep their commands in streams of their own, so an allocator has nothing to free.

Source: observed: the title disassembled at +0x4e9b573..+0x4e9b588, its run past the call under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12commandallocator-reset.
Used by: `tempo_gpu::allocator::Reset`.

## A draw runs on the host with the state its list set before it, whose console-only parts are at their defaults

A submitted list's state (topology, pipeline, root signature and arguments, render targets and
depth-stencil view, viewports, scissor rectangles, stencil reference, blend factor and depth
bounds) is kept from the commands before a draw, across the list's runs, and set on the host list
at each draw, before `DrawInstanced` with the title's four numbers. A list starts with no state, as
on the PC; the graphics and compute pipes each keep a root signature and arguments, and a
different root signature drops the arguments set before it on its pipe, the same one set again
keeps them. The pipeline is
the host's of the title's (docs/notes/translation.md), with its root signature, whose parameters
keep the title's indices; a root shader resource view is the GPU's copy of the buffer holding its
address (docs/notes/gpu-memory.md). Topologies 1 to 5 are the host's `D3D_PRIMITIVE_TOPOLOGY`
values, and the rectangle list (17) is drawn as a triangle list (docs/notes/translation.md);
render targets must be in the render target layout (2) and the depth-stencil target in a
depth-stencil layout (4, write, or 5, read). A descriptor table is the host's table of its views
(docs/notes/d3d12-descriptors.md); vertex buffers are the GPU's copies of the buffers holding
them, by input slot from 0 as the title set them.

Three settings the host has no command for are checked at the values the host draws with:

- `RSSetShadingRate` with rate 0 (`D3D12_SHADING_RATE_1X1`) and both combiners 0
  (`D3D12_SHADING_RATE_COMBINER_PASSTHROUGH`), the host's default ("A NULL pointer is equivalent to
  the default shading combiners, which are both D3D12_SHADING_RATE_COMBINER_PASSTHROUGH");
- a sample mask of all ones, every sample of the quad's pixels written;
- `ForceDepthOrder(false)`, nothing forced.

The title sets exactly these before its first screen's draws. Anything else panics. A root
unordered access view in a draw also panics: the GPU's writes are not copied back to the title's
memory yet.

An indexed draw sets the index buffer the title set, the GPU's copy of the memory holding it with
the title's format (`R16_UINT` 57 or `R32_UINT` 42, the PC's values), before
`DrawIndexedInstanced` with the title's five numbers.

A dispatch runs the same way with the compute pipe's state: the pipeline, the compute root
signature and arguments, then `Dispatch` with the title's three counts. On the first screen the
frame's one dispatch, 5 x 5 x 21 groups of 8 x 8 x 1, writes a 33 x 33 x 33 `R16G16B16A16_FLOAT`
texture through an unordered access view in its table (docs/notes/d3d12-descriptors.md) and reads
two constant buffers and a 2D texture the CPU wrote (docs/notes/gpu-memory.md). Read back after
its 301st run, every texel (x, y, z) of that texture held (x / 32, y / 32, z / 32, 1) to within
0.00001, an identity colour table; no draw of the screen reads it.

Source: public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist5-rssetshadingrate,
https://learn.microsoft.com/en-us/windows/win32/api/d3dcommon/ne-d3dcommon-d3d_primitive_topology,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_barrier_layout,
https://learn.microsoft.com/en-us/windows/win32/direct3d12/using-a-root-signature ("If a root
signature is changed on a command list, all previous root signature bindings become stale");
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-dispatch;
observed: the commands of a frame of the first screen (`tempo run` with a temporary dump of each
submitted list), the background's draw read back: a pixel of its target holds (0, 0, 0, 255)
after it, (0, 0, 0, 0) before, and the dispatch's texture read back (a local readback in a
`tempo run`).
Used by: `tempo_gpu::record::{State, set, Recorder::set_draw, Recorder::dispatch}`.
