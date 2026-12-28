# Resources

## The title's first resource is a buffer placed at an address inside its low placeholder

After the descriptor increment (docs/notes/d3d12-descriptors.md) the title fills a 0x40-byte
description on the stack (stores at +0, +8, +0x10, +0x18 and 32 bytes at +0x20): dimension 1 (`D3D12_RESOURCE_DIMENSION_BUFFER`), alignment 0, width
from `rsi`, height, depth and mip levels 1, sample count 1, then more words from a register. It
calls the device's table entry at +0x428 (slot 133) with `rdx` = an address, `r8` = the
description, `r9d` = 0xffffffff and on the stack 0, an IID in `.rdata` (+0x63fa690,
{696442BE-A72E-4059-BC79-5B5C98040FAD}, `IID_ID3D12Resource` in the Windows SDK's `d3d12.h`) and a
local for the resource. The HRESULT goes to the function at +0x4e9b660, and a negative one skips
what follows.

In one run the call was (0x12da0000, a buffer of 182452224 bytes, flags 0x20004): the buffer lies
inside the 0xb900000-byte placeholder the title had reserved at 0x122a0000 in that run
(docs/notes/hle-memory.md), from 0xb00000 into it to 0x10000 before its end. Flag 4 is `D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS`.

0x40 bytes is the size of `D3D12_RESOURCE_DESC1` (a `D3D12_RESOURCE_DESC` then a
`D3D12_MIP_REGION`), and 0xffffffff is `D3D12_BARRIER_LAYOUT_UNDEFINED` in the Windows SDK's
`um/d3d12.h`.

Source: observed: the title disassembled at +0x1e867f0..+0x1e8686e, the IID read from the file,
the call logged by `tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_resource_desc1,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_barrier_layout,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_resource_flags, the
Windows SDK's `um/d3d12.h` 10.0.26100.0.
Used by: `tempo_gpu::resource::PlaceResourceAtAddress`, which keeps the address and description
(architecture decision 2: the title's memory is host memory at the same addresses).

## After it the title asks the descriptor increment of heap types 0 to 4

Logged by `tempo run`: `GetDescriptorHandleIncrementSize` with 0, 1, 2, 3, then 4, one more than
the PC's `D3D12_DESCRIPTOR_HEAP_TYPE` has (0 to 3, `NUM_TYPES` = 4), then 0 again; then
`CreateDescriptorHeap`.

Source: observed: `tempo run` on the title; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_descriptor_heap_type.
Used by: `tempo_gpu::descriptor::SIZES`.

## The title asks the allocation info of a 3840x2160 render target, first trying a 4 KiB alignment for small ones

Code at +0x343f96..+0x344197 builds a `D3D12_RESOURCE_DESC` and calls the device's table entry at
+0xc8 (slot 25, `GetResourceAllocationInfo` as on the PC) with `rcx` = a 16-byte result on the
stack, `rdx` = the device, `r8d` = 1 (the visible-node mask), `r9d` = 1 description and the
description on the stack: the method is a C function returning `D3D12_RESOURCE_ALLOCATION_INFO`
through a hidden first pointer. When the resource is neither a render target nor depth-stencil
(flags & 3 == 0) and small (at most 0x80007 bytes by the title's estimate), it first asks with
alignment 0x1000 and keeps the answer only if the alignment comes back 0x1000; otherwise it asks
again with alignment 0. When the layout is 0 and a code is 4, it sets the layout to 0x105 first.

In our run the only request so far was dimension 3 (`TEXTURE2D`), 3840 x 2160, one mip,
format 28 (`R8G8B8A8_UNORM`), one sample, layout 0, flags 0x300005: render target and unordered
access (`0x1 | 0x4`), and 0x300000, which are not PC flags. The buffer the title placed earlier
carried 0x20000 (docs/notes/d3d12-resources.md, first section), also not a PC flag. Layouts from
0x100 are not the PC's either (the PC's are 0 to 3).

`gpu` answers with the host's allocation info, the description passed without the non-PC flags it
has seen and with layouts from 0x100 as `UNKNOWN`: for that render target 33423360 bytes aligned to
0x10000. These are the host's sizes, not the console's, which phase 5 (detiling) will need. A
texture in layout 0x100 takes our layout's size instead (docs/notes/xg-texture-layouts.md).

Source: observed: the title disassembled at +0x343f96..+0x344197, the request logged by `tempo run`;
public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-getresourceallocationinfo(uint_uint_constd3d12_resource_desc),
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_resource_flags,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_texture_layout.
Used by: `tempo_gpu::resource::{GetResourceAllocationInfo, host_desc}`.

## Its first committed resource is that render target, in a default heap that allows display

Code at +0x193e150..+0x193e1be calls the device's table entry at +0x3f8 (slot 127,
`ID3D12Device10::CreateCommittedResource3` as on the PC) with heap properties from `.rdata`
(+0x615c090: type 1 `DEFAULT`, CPU page property 0, memory pool 0, creation node mask 1) and
visible node mask 1, heap flags 8 (`D3D12_HEAP_FLAG_ALLOW_DISPLAY`), a `D3D12_RESOURCE_DESC1`, an
initial layout from a function at +0x1f75ba0, a clear value or null, no protected session, no
castable formats, the IID of `ID3D12Resource` (+0x63fa690) and an out pointer. The HRESULT goes to
+0x4e9b660, as after the placed resource.

In our run it was the render target of the allocation-info request above (3840 x 2160,
`R8G8B8A8_UNORM`, flags 0x300005), layout 3 (`D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS`), with a
clear value.

A committed resource has memory of its own. `gpu` takes it from the title's allocator, as the
console's runtime takes its allocations through the title's allocation hooks (the descriptor
heaps, docs/notes/d3d12-descriptors.md), with the size and alignment `GetResourceAllocationInfo`
gives, and places the resource there.

Source: observed: the title disassembled at +0x193e150..+0x193e1c8, the heap properties and the IID
read from the file, the call logged by `tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device10-createcommittedresource3,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_heap_flags,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_barrier_layout, the Windows SDK's
`um/d3d12.h` 10.0.26100.0 (`UNORDERED_ACCESS` = 3).
Used by: `tempo_gpu::resource::CreateCommittedResource3`.

## The title serves its display targets' memory itself, from a block asked for with 2 MiB pages, and checks they used it up

The function at +0x247ad10 sets a local `{next: 0, size}` with size 0x4000000 (64 MiB; 0x5200000
when a function at +0x75140 returns true) and, through +0x5c8f990, pushes onto its allocation hooks
a handler at +0x56a2a60 with that local as context; after creating its render targets (two in our
run, through +0xcc2780) it pops it (+0x5c8fa70). The handler passes on every request whose
page-size bits (14 and 15 of the attributes) are not 2; for those that are, on the first one it
asks the next allocator for the whole block and keeps its base in a global (+0x75e6ff0), then
serves each request at `next`, rounded up to 64 KiB, while it fits. Back in +0x247ad10 it computes
`size - next + base` and executes `int3` (+0x247af2d) unless that is below 0x200000: the targets
must leave less than 2 MiB of the block unused.

So the console's runtime asks the title's allocator for these committed resources with 2 MiB
pages. In our run, asking with 64 KiB pages left the block unused and the title stopped at the
`int3` (exit code 3 without a debugger; under cdb, a break at +0x247af2d with the local at
`{0, 0x4000000}`). Asking with 2 MiB pages for resources of at least 2 MiB, the two targets of
33423360 bytes each took the block at its base and base + 0x1fe0000, and the title went on.

Source: observed: the title disassembled at +0x247ad10..+0x247af57, +0x5c8f990..+0x5c8f9ee and
+0x56a2a60..+0x56a2afe; the values read under cdb at +0x247af14; the allocations logged by
`tempo run`.
Used by: `tempo_gpu::resource::committed_memory`. Below 2 MiB, 64 KiB pages are a guess: no request
of that size has been seen yet.

## The title also asks allocation info from one `D3D12_RESOURCE_DESC1`, with an entry for where it goes

Code at +0xabfdc9..+0xabfe1b, on the texture path that builds its description at +0xc4b010
(called from +0x193df7a), calls the device's table entry at +0x360 (slot 108) with `rcx` = a
16-byte result, `rdx` = the device, `r8d` = 1, `r9d` = 1 and on the stack a description and an
array of one entry or a local, the shape of the PC's `GetResourceAllocationInfo2` returning
`D3D12_RESOURCE_ALLOCATION_INFO` through a hidden first pointer. When the answer's alignment is
0x1000 it keeps it; it then requires the size's high 32 bits to be 0 (`int3` otherwise).

`gpu` answers as for `GetResourceAllocationInfo`, the description passed without its (empty)
sampler feedback mip region, and the host's `GetResourceAllocationInfo1` filling the entry.

Source: observed: the title disassembled at +0xabfdb0..+0xabfe2c, its run past the call under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device8-getresourceallocationinfo2(uint_uint_constd3d12_resource_desc1_d3d12_resource_allocation_info1).
Used by: `tempo_gpu::resource::{GetResourceAllocationInfo2, allocation, plain}`.

## The title also places textures, with an initial layout and a clear value

In our run, after its pipelines, the title placed two 1 x 1 textures of 4 samples and one mip
through `PlaceResourceAtAddress`: a render target (format 28 `R8G8B8A8_UNORM`, flags 1
`ALLOW_RENDER_TARGET`) and a depth-stencil (format 19 `D32_FLOAT_S8X24_UINT`, flags 2
`ALLOW_DEPTH_STENCIL`), each 4 MiB after the last, with initial layout 6
(`D3D12_BARRIER_LAYOUT_SHADER_RESOURCE`) and a clear value on the stack. Buffers come with
`D3D12_BARRIER_LAYOUT_UNDEFINED` and no clear value.

Source: observed: the calls logged by `tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_barrier_layout.
Used by: `tempo_gpu::resource::PlaceResourceAtAddress`.

## Later textures carry two more console flags, 0x400000 and 0x800000

Right after its first present the title places a 994 x 624 texture of format 87
(`B8G8R8A8_UNORM`) with flags 0xc00005: render target and unordered access (`0x1 | 0x4`), and
0x400000 and 0x800000, which are not PC flags.

`gpu` takes both as hints of how the console stores the texture, as it takes 0x100000 and
0x200000, and leaves them out of the host's description.

Source: observed: the description logged by `tempo run` when `host_desc` refused it; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_resource_flags.
Used by: `tempo_gpu::resource::{CONSOLE_HINTS, host_desc}`.

## The title asks a resource's GPU address, and keeps addresses without resources beside them

A function at +0x4ecc8f0 takes a wrapper of the title's: when it holds a resource object (+0x20)
it calls the resource's table entry at +0x58 (slot 11, `GetGPUVirtualAddress` as on the PC), and
otherwise reads an address the wrapper holds itself (+0x18). Either way, an address inside a range
the title keeps in globals (+0x9e1dac0, size +0x9e1dac8) is moved by the difference to another
base (+0x9e1dad0).

On the PC, `GetGPUVirtualAddress` returns where a buffer is for the GPU (0 for textures). `gpu`
returns where the resource is in the title's memory for every resource: the title's memory is
where the GPU sees it (architecture decision 2), as the value writes already show
(docs/notes/d3d12-command-lists.md).

Source: observed: the title disassembled at +0x4ecc8f0..+0x4ecc936, its run past the call under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12resource-getgpuvirtualaddress.
Used by: `tempo_gpu::resource::GetGPUVirtualAddress`.

## The title reads a resource's description back and changes its format and flags

Code at +0x501f7fc..+0x501f811 calls the resource's table entry at +0x50 (slot 10, `GetDesc` as on
the PC) with the resource and the address of a local, which a C function returning a structure
fills; it then writes a u32 at +0x20 of the local and clears bits 0 and 2 of the byte at +0x30.
In the PC's `D3D12_RESOURCE_DESC` those are the format and the flags' render target and unordered
access bits.

`gpu` writes the description the title made the resource with, as given.

Source: observed: the title disassembled at +0x501f7fc..+0x501f815, its run past the call under
`tempo run`; public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12resource-getdesc,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_resource_desc.
Used by: `tempo_gpu::resource::GetDesc`.

## The title asks unordered access to formats the host has none for

The title asks the allocation info of a 2560 x 1440 texture of format 86 (`B5G5R5A1_UNORM`) with
flags 5, render target and unordered access, and the host answers a size of `UINT64_MAX`: it
refuses the description. On our host (NVIDIA), the format support of formats 85 and 86
(`B5G6R5_UNORM`, `B5G5R5A1_UNORM`) has no typed unordered access view and no typed store, which
the 32-bit formats 10, 28 and 87 have.

When the host refuses, `gpu` asks again with the unordered access flag left out of each
description whose format has no typed unordered access view on the host, and the render target
flag left out of each whose format the host cannot render to, and panics if the host still
refuses. The title also asks a 2560 x 1440 texture of format 115 (`B4G4R4A4_UNORM`) with flags 1,
render target, which the host refuses and takes without it (hle's log); it is now held in a
format of eight bits a channel, below. The size is the host's either way.

Source: observed: the description logged by `tempo run` when the host refused it, the host's
`CheckFeatureSupport(D3D12_FEATURE_FORMAT_SUPPORT)` for formats 10, 28, 85, 86 and 87 on our
machine; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_feature_data_format_support,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_format_support1.
Used by: `tempo_gpu::resource::{allocation, without_unordered_access}`.

## Its depth textures carry console flags 0x80000000, 0x4000000 and 0x1000000

The title asks the allocation info of 2560 x 1440 textures of format 19 (`D32_FLOAT_S8X24_UINT`)
with flags 0x80300006 (depth-stencil and unordered access, with 0x300000 and 0x80000000) and
0x4800002 (depth-stencil, with 0x800000 and 0x4000000), and later of a 128 x 128 one of the same
format with flags 0x1800002 (depth-stencil, with 0x800000 and 0x1000000). 0x80000000, 0x4000000
and 0x1000000 are not PC flags.

`gpu` takes both as hints of how the console stores the texture, as it takes the others, and
leaves them out of the host's description; the first texture's unordered access is left out of
its size as above.

Source: observed: the descriptions logged by `tempo run` when `host_desc` refused them; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_resource_flags.
Used by: `tempo_gpu::resource::{CONSOLE_HINTS, host_desc}`.

## The title maps a texture's subresource 0 to write a mip level through it

Code at +0x5121861..+0x5121898 calls the resource's table entry at +0x40 (slot 8, `Map` as on the
PC) with the resource, subresource 0, a range whose start is a mip level's offset from the layout
its texture computer gave (docs/notes/xg-texture-layouts.md) and whose end is that plus the level's
size, and a place for the pointer.

The resource is in the title's memory (architecture decision 2), so `gpu` writes its address as
the pointer to subresource 0; the range, what the title will read, is only logged.

Source: observed: the title disassembled at +0x5121860..+0x51218ab, its run past the call under
`tempo run`; public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12resource-map.
Used by: `tempo_gpu::resource::Map`.

## The title unmaps what it mapped

A function at +0x4e8abe0, called from +0x20a8f4f after the title wrote a texture's texels, ends
in the resource's table entry at +0x48 (slot 9, `Unmap` as on the PC) with subresource 0.

`gpu` has nothing to give back: the resource is the title's memory, and what the title wrote
reaches the GPU as all its memory does (architecture decision 2).

On the story's load the title also unmaps a subresource it did not map: for a 128 x 72 texture of
7 mips (`R32_FLOAT`, layout 0x100) it maps subresource 0 with the range [0, 0x9000), unmaps
subresource 0, maps subresource 0 with [0x9000, 0xb400) (mip 1 in our layout, 64 x 36 texels of 4
bytes after mip 0's 0x9000 bytes), then unmaps subresource 1, the mip it read. So `Unmap` takes any
subresource the resource has; one it lacks panics.

Source: observed: the title disassembled at +0x4e8abe0..+0x4e8ac07 and +0x20a8f4a..+0x20a8f54,
its run past the call under `tempo run`; the map and unmap calls of that texture in `gpu`'s debug
log of a `tempo run` that loads the story; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12resource-unmap.
Used by: `tempo_gpu::resource::Unmap`.

## The title uses the console's 16-bit depth with stencil, format 118

The title asks the allocation info of a texture of format 118 (the call at +0x344183, from
+0x51fbdb0), which the host's `CheckFeatureSupport` refuses. The PC's formats skip 116 to 129;
the console's add `R10G10B10_7E3_A2_FLOAT` 116, `R10G10B10_6E4_A2_FLOAT` 117,
`D16_UNORM_S8_UINT` 118, `R16_UNORM_X8_TYPELESS` 119, `X16_TYPELESS_G8_UINT` 120,
`R10G10B10_SNORM_A2_UNORM` 189 and `R4G4_UNORM` 190: 118 is a depth-stencil format, 119 and 120 its
depth and stencil views.

`gpu` gives the host `D24_UNORM_S8_UINT` (45) for 118, and `R24_UNORM_X8_TYPELESS` (46) and
`X24_TYPELESS_G8_UINT` (47) for its views: the host has no 16-bit depth with stencil, and 24-bit
unorm depth holds every 16-bit value's order. The other console formats panic, naming themselves,
until the title uses one.

Source: observed: the panic of `tempo run` in the host's `CheckFeatureSupport` and the stack taken
with cdb; public: `DirectXTex/DirectXTexP.h` and `DirectXTexUtil.cpp` in
https://github.com/microsoft/DirectXTex (the `XBOX_DXGI_FORMAT_*` values, and 118 to 120 among its
depth-stencil and planar formats), `shared/dxgiformat.h` in the Windows SDK 10.0.26100.0.
Used by: `tempo_gpu::resource::{host_format, CONSOLE_FORMATS, host_desc}`.

## The title commits buffers in upload heaps

The title creates a committed buffer of 115200 bytes with `CreateCommittedResource3` in a heap of
type 2, `D3D12_HEAP_TYPE_UPLOAD` ("best for CPU-write-once, GPU-read-once data"), with the default
page property and pool.

`gpu` takes it as it takes default and readback heaps: the resource's memory is the title's, which
the CPU and the GPU both reach.

Source: observed: the panic of `tempo run` naming the description; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_heap_type.
Used by: `tempo_gpu::resource::{HEAP_TYPES, heap_wanted}`.

## A texture the GPU uses gets a host texture of its own, made at first use in the layout the title made it with

The host GPU does not read the title's memory. A texture the title's GPU work names (a view in a
render target or a barrier) gets a committed host texture of the host's description of it
(`host_desc`, above), in a default heap, the first time; it is the texture's one copy, the
title's memory under it left as it was. Textures are keyed by address and description, as views
see them (docs/notes/d3d12-descriptors.md), and the host texture goes when the last title
resource of that key does. It is made in the layout the title made the texture with, as
`CreateCommittedResource3` takes it ("Initial layout of texture resource,
D3D12_BARRIER_LAYOUT_UNDEFINED for buffers"): a texture made in `UNDEFINED`, which the title's
first barrier on it takes from `UNDEFINED` (docs/notes/d3d12-command-lists.md), is made in
`COMMON`.

Source: public:
https://microsoft.github.io/DirectX-Specs/d3d/D3D12EnhancedBarriers.html (`CreateCommittedResource3`,
"Buffers may only use D3D12_BARRIER_LAYOUT_UNDEFINED as an initial layout"); observed: the
layouts of the run in docs/notes/d3d12-command-lists.md.
Used by: `tempo_gpu::hosted`.

## A depth texture with unordered access is the host's depth-stencil alone

Past the first screen the title places 768 x 768 textures of 6 slices in `R16_TYPELESS` with flags
0x80300006 (depth-stencil and unordered access, with console hints), made in layout 3
(`UNORDERED_ACCESS`). The host refuses a texture of both: `CreateCommittedResource3` of that
description, without the hints, returned `E_INVALIDARG`.

So the host texture of a texture with both flags is made without unordered access. The title's
layout 3 of such a texture is `COMMON` on the host, its made layout included, and its barriers'
access lose `UNORDERED_ACCESS` (the common access if nothing is left), as a texture without the
flag can take. An unordered access view of it panics: the title has not been seen to write it
that way, and when it does, the host will need a second texture for it.

Source: observed: the host's refusal in a local log of a `tempo run` (2026-12-08), then four such
textures made and the runs past them; public:
https://microsoft.github.io/DirectX-Specs/d3d/D3D12EnhancedBarriers.html (layouts and accesses).
Used by: `tempo_gpu::hosted` (`unordered_on_host`, `layout_on_host`, `Texture::{host_layout,
host_access, unordered}`), `tempo_gpu::record::texture_barrier`, `tempo_gpu::table::Tables::unordered`.

## From the Agility SDK 1.621 the host's depth textures can take unordered access, and it gains nothing

The refusal above is the runtime's rule, not the card's. The Agility SDK 1.621.0 lists "UAVs of
depth/stencil textures promoted to retail", and its header names the query,
`D3D12_FEATURE_UAV_OF_DEPTH_STENCIL` (81), answered with whether the driver does it. On an RTX 4090
with driver 621.47 the answer is yes, and a texture made with both flags takes a depth view and an
unordered access view in the colour format of its family, as on the console.

It was built and taken out again (2026-12-28), with the title's 16-bit shadow maps written where they are.
The copies between them and their colour twins fell from 0.24 to 0.32 ms of the card a frame, on a street at
night at 1080p, to 0.07 to 0.09 ms. The frame did not follow. The same build with and without it, two
runs a side, frames a second at 3840x2160 with the title's upscaler:

| place | written where they are | through the twins |
| --- | --- | --- |
| street in rain | 64.0, 65.0 | 64.6, 65.9 |
| street at night | 50.7, 53.5 | 53.1, 53.0 |
| beach | 72.5, 73.3 | 74.0, 74.7 |

Nor for the textures with a stencil plane: written in place by the title's tiled lighting, which draws against
both planes at once right after, they cost more than the copies (a compute pass that wrote both). A new
runtime also has every player's driver make its pipelines again once. So the twins stay, and the runtime at
1.620.2.

Source: public: https://www.nuget.org/packages/Microsoft.Direct3D.D3D12/1.621.0 (its README and
`d3d12.h`); measured: `TEMPO_CARD_TIMES=1` and the runs above, on the machine above.

## A texture of four or five bits a channel is held in eight on the host

The title places a 2560 x 1440 render target of format 115 (`B4G4R4A4_UNORM`), and the host
refuses to make it: `CreateCommittedResource3` returned `E_INVALIDARG`. It later places a 2560 x
1440 texture of format 86 (`B5G5R5A1_UNORM`) with flags 0x300005, render target and unordered
access with console hints, which the host refuses as well: it has no typed unordered access for
that format (above).

The host holds such a texture, and every view and pipeline target of those formats, in
`R8G8B8A8_UNORM`: the same four unorm channels, which a program reads and writes alike, with
more bits each. A draw's colour lands in eight bits where the console keeps four or five; the two agree
once the console's value is read at four bits, and a comparison with the console is still to
show whether anything reads the difference. The texels the title would put in memory are not the
host's, so a copy of such a texture panics, and so does a fill from the title's memory other
than a target's in layout 0, which is filled with zeros when its memory is all zeros, as any
target is (zeros are zeros in both formats). The title reads a 1024 x 4096 one, made in
`SHADER_RESOURCE` at 5.7 s, at 35 s with nothing written to it: its 8 MiB are zeros.

Source: observed: the host's refusals in local logs of `tempo run` (2026-12-08); public:
https://learn.microsoft.com/en-us/windows/win32/api/dxgiformat/ne-dxgiformat-dxgi_format
(`DXGI_FORMAT_B5G5R5A1_UNORM`, `DXGI_FORMAT_B4G4R4A4_UNORM`, `DXGI_FORMAT_R8G8B8A8_UNORM`),
observed: the texture's memory counted in a run.
Used by: `tempo_gpu::resource::{host_format, texels_differ}`, `tempo_gpu::table::Tables::fill`,
`tempo_gpu::list::texture_copy`, `tempo_gpu::pipeline` (target formats).
