# Descriptors

## The title sizes its descriptor memory itself, from the device's descriptor increment

A function at +0x5c5ff00 calls the device's table entry at +0x78 (slot 15,
`GetDescriptorHandleIncrementSize`, as on the PC) with `edx` = 0
(`D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV`), multiplies two descriptor counts from its globals by
the result, rounds each product up to 64 KiB and goes on to allocate memory of those sizes. Right
after, the title reserves memory below 4 GiB and maps physical pages into it
(docs/notes/hle-memory.md). The descriptors therefore live in memory the title owns, laid out with
the increment the device reports, so the increment must be the size the title's own code writes
each descriptor in.

`GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE)` "returns the size of the handle
increment for the given type of descriptor heap, including any necessary padding".

Source: observed: the title disassembled at +0x5c5ff00..+0x5c5ffaf, the trap at the call
(`ID3D12Device::GetDescriptorHandleIncrementSize, called from <exe>+0x5c5ff32`);
public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-getdescriptorhandleincrementsize.
Used by: `tempo_gpu::descriptor::GetDescriptorHandleIncrementSize`, which reports the console's
sizes (architecture decision 3: the title's descriptors are decoded when bound).

## A descriptor heap's memory comes from the title's own allocation hooks

The title exports one symbol, `__XMemAllocationHooks__` (+0x6844380), two pointers: +0x4deb420 and
+0x4e38ec0. The first is an allocator taking a size (`rcx`) and a 64-bit word of attributes
(`rdx`): it takes bits 16 to 23 of the attributes (`bextr` with 0x810) as an index into a table of
lists (+0x6843370, 8 bytes each), keeps the list's entries made for the calling thread or for any
thread, and calls the first, each entry able to pass the call on to the next.

Before creating a descriptor heap, the function at +0x1cf3280 can register an entry with
+0x5c8f990: the entry goes on the list at +0x6843770, which is index 128 of that table, with the
handler +0x5eb2730 and a pair (address, size), the size being the heap's descriptor count times
`GetDescriptorHandleIncrementSize` of its type. The handler returns the address if bits 0 to 13 of
the attributes are 4 and the size asked is exactly the pair's; otherwise it passes the call on.
The function then calls the device's entry at +0x70 (slot 14, `CreateDescriptorHeap`, as on the
PC) with a `D3D12_DESCRIPTOR_HEAP_DESC` (type, count, flags, node mask 1), an IID in `.rdata`
(+0x61e0628, {8EFB471D-616C-4F49-90F7-127BB763FA51}, `IID_ID3D12DescriptorHeap` in the Windows
SDK's `d3d12.h`) and a local for the heap; then the heap's entry at +0x48 (slot 9,
`GetCPUDescriptorHandleForHeapStart`), whose result in `rax` must equal the registered address, or
an `int3` is hit. With flag 1 (`D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE`) it also calls the entry
at +0x50 (slot 10, `GetGPUDescriptorHandleForHeapStart`) and keeps the GPU start minus the CPU
start.

So the heap's memory is what the title's allocator returns for that size, with 128 in bits 16 to 23
of the attributes and 4 in bits 0 to 13, and the heap's CPU start is that memory.

Source: observed: the title's export table, the title disassembled at +0x4deb420..+0x4deb4fc,
+0x5c8f990..+0x5c8f9f4, +0x5eb2730..+0x5eb2754 and +0x1cf3280..+0x1cf33a7, the IID read from the
file, the trap at the call (`ID3D12Device::CreateDescriptorHeap, called from <exe>+0x1cf32fd`);
public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_descriptor_heap_desc,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_descriptor_heap_flags.
Used by: `tempo_mem::title_alloc`, `tempo_gpu::descriptor::CreateDescriptorHeap`. The other
attribute bits are 0 there, our choice: the handler that answers does not read them.

## The title's first views are null shader resource views of R32_UINT, one per view dimension

Right after its descriptor heaps, the title calls a wrapper at +0x164ee0 five times (+0x247905a to
+0x24790b5) with no resource, a 40-byte description on the stack and a destination handle read from
a global. The wrapper calls the device's table entry at +0x90 (slot 18, `CreateShaderResourceView`,
as on the PC) with (resource, description, handle), then a function at +0x4ecc830 with the handle
and 0, which only writes back the cache lines of the descriptor (`clwb`) and reads nothing.

The description is `D3D12_SHADER_RESOURCE_VIEW_DESC`: format 0x2a (`DXGI_FORMAT_R32_UINT`), view
dimension 2 (`TEXTURE1D`), then the other calls change only the dimension (to 9, 8 and the values
of two registers); component mapping 0x1688, `D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING`; the rest
zero. "A null pResource is used to initialize a null descriptor, which guarantees D3D11-like null
binding behavior (reading 0s, writes are discarded), but must have a valid pDesc in order to
determine the descriptor type."

In one run the five dimensions were 2, 4, 9, 8 and 1 (`TEXTURE1D`, `TEXTURE2D`, `TEXTURECUBE`,
`TEXTURE3D`, `BUFFER`), at five consecutive 32-byte descriptors.

Source: observed: the title disassembled at +0x2478fd0..+0x24790b5, +0x164ee0..+0x164f0b and
+0x4ecc830..+0x4ecc884, the trap at the call (`ID3D12Device::CreateShaderResourceView, called from <exe>+0x164f01`);
public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-createshaderresourceview,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_shader_resource_view_desc,
the Windows SDK's `um/d3d12.h` (`D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING`).
Used by: `tempo_gpu::descriptor::CreateShaderResourceView`.

## Then five null unordered access views of R32_UINT

After the null shader resource views the title calls a wrapper at +0x16475f0 five times
(+0x24791cf to +0x2479224) with no resource, a 40-byte description on the stack and a new
destination handle. The wrapper calls the device's table entry at +0x98 (slot 19,
`CreateUnorderedAccessView`, as on the PC) with (resource, no counter resource, description,
handle), then the same cache-line write-back as for the shader resource views.

The description is `D3D12_UNORDERED_ACCESS_VIEW_DESC`: format 0x2a (`DXGI_FORMAT_R32_UINT`), the
dimension, the rest zero. In one run the dimensions were 2, 4, 5, 8 and 1 (`TEXTURE1D`,
`TEXTURE2D`, `TEXTURE2DARRAY`, `TEXTURE3D`, `BUFFER`), at consecutive 32-byte descriptors. Another
caller of the wrapper (+0x1647460) builds descriptions for a resource: formats 0x38, 0x29 or 0x3e,
dimensions 2, 5 or 8, with mip slices and, for 3D, a depth of the resource's depth shifted by the mip.

Source: observed: the title disassembled at +0x24791a8..+0x2479224, +0x16475f0..+0x1647620 and
+0x1647460..+0x16475de, the calls logged by `tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-createunorderedaccessview,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_unordered_access_view_desc.
Used by: `tempo_gpu::descriptor::CreateUnorderedAccessView`.

## Then a null constant buffer view

The title's next view is a constant buffer view through the device's table entry at +0x88
(slot 17, `CreateConstantBufferView`, as on the PC), with a `D3D12_CONSTANT_BUFFER_VIEW_DESC` of
location 0 and size 0, at a new handle; the title would write the descriptor itself if the device's
byte at +0x18 were 0 (docs/notes/d3d12-device.md).

Source: observed: the title disassembled at +0x2479229..+0x2479280; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-createconstantbufferview,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_constant_buffer_view_desc.
Used by: `tempo_gpu::descriptor::CreateConstantBufferView`.

## Then a raw-buffer view of the placed buffer, made without its resource object

Right after the descriptor heaps the title makes
one shader resource view through a wrapper at +0x4ecc800, which calls the device's table entry at
+0x230 (slot 70) with (a resource description, a view description, the handle) and then the same
cache-line write-back as the other views. No resource object is passed.

The resource description is 0x38 bytes, the PC's `D3D12_RESOURCE_DESC`: dimension 1 (buffer),
width 182452224, the width of the buffer the title placed (docs/notes/d3d12-resources.md), height,
depth, mips and sample count 1, layout 1 (`ROW_MAJOR`), flags 0. The view description starts as the
PC's `D3D12_SHADER_RESOURCE_VIEW_DESC`: format 0x27 (`R32_TYPELESS`), dimension 1 (`BUFFER`),
mapping 0x1688, first element 0, 45613056 elements (the width over 4), stride 0, flags 1
(`D3D12_BUFFER_SRV_FLAG_RAW`); the four bytes after the flags, padding of the union, were 0xffff. At
+40 it holds the placed buffer's address (0x1eb00000 in that run, the address the title had placed
the buffer at); the 16 bytes after it were zero. The view went to 0x220 bytes (17 descriptors) into
the shader-visible heap.

Source: observed: the title disassembled at +0x4ecc800..+0x4ecc82b, the call logged by
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_resource_desc,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_buffer_srv,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_buffer_srv_flags.
Used by: `tempo_gpu::descriptor::CreateShaderResourceViewAtAddress`, which keeps both
descriptions, with padding zeroed, and the address at +40.

## After A, raw views of textures not placed yet: address 0

Right after A on the first screen, the title makes ten views through slot 70 whose address at +40 is
0. Their resource descriptions are 2D textures (dimension 3):
- 32 x 16, format 28 (`R8G8B8A8_UNORM`);
- 128 x 4, format 11;
- arrays of 512 x 512 and 256 x 256 (up to 64 slices, 10 or 9 mips) in formats 98, 83 and 71.

Their layout is 0x105 or 0x10a. Their view descriptions say 2D texture (4) or 2D texture array
(5), with the default component mapping 0x1688. The next calls place textures of those
descriptions (`PlaceResourceAtAddress`, docs/notes/d3d12-resources.md) at addresses of their own.

So a view's address may still be 0 when it is made. `gpu` keeps such a view as it is. A table that
reads it while its address is still 0 panics; the view written again with an address replaces it.

Source: observed — `tempo run` on the title with A pressed (`local/phase6/press.ps1`), the ten
calls logged with both descriptions, 2026-12-06.
Used by: `tempo_gpu::descriptor::CreateShaderResourceViewAtAddress`,
`tempo_gpu::table` (the panics on reading).

## Bink's color table is a raw view of a 3D texture

The first program of the Bink video after A reads, at register t10 of space 1, a texture its code
samples with three coordinates (docs/notes/translation.md). Its table holds a raw view whose resource
description is a 3D texture (dimension 4) of 1 x 1 x 1, one mip, format 28 (`R8G8B8A8_UNORM`),
layout 0x100, flags 0x300000. `gpu` makes the host's texture of a raw view of the dimension the
program reads, 2D or 3D. A raw view of another dimension panics.

Later the title reads a raw view of a 133 x 1 texture (`R8G8B8A8_UNORM_SRGB`) at an address
0xf300 bytes into a 64 KiB block: its bytes are 256 bytes past a multiple of 512, where a copy
from a buffer to a texture cannot start (`D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT`). Bytes not
at that alignment in their memory's GPU copy are first copied to the start of a buffer of ours,
a buffer copy having no such alignment, then from there to the texture.

Source: observed: `tempo run` on the title with A pressed and pipelines that do not translate
skipped (a local patch, `local/phase6/skip-pipelines.patch`), the panic of the table naming the
view, 2026-12-07; the panic naming the 133 x 1 view's offset, 2026-12-08; public:
https://learn.microsoft.com/en-us/windows/win32/direct3d12/upload-and-readback-of-texture-data
(placed footprints at `D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT`),
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-copybufferregion.
Used by: `tempo_gpu::table` (raw views of textures, `Fill::staged`), `tempo_gpu::record` (fills).

## A render target view of each display target

After creating each of its display render targets (docs/notes/d3d12-resources.md) the title, in a
function at +0xcc2960, takes a handle in its render target heap (+0xcc2a60), zeroes a 24-byte
description on the stack, fills format, dimension and slices from its texture, and calls the
device's table entry at +0xa0 (slot 20, `CreateRenderTargetView`, as on the PC) with (the resource,
the description, the handle). In our run: two views, format 28 (`R8G8B8A8_UNORM`), dimension 4
(`TEXTURE2D`), mip 0, at handles 112 bytes apart (the render target increment).

Source: observed: the title disassembled at +0xcc2960..+0xcc2a5c, the calls logged by `tempo run`;
public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-createrendertargetview,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_render_target_view_desc.
Used by: `tempo_gpu::descriptor::CreateRenderTargetView`, which writes the first 32 bytes of the
descriptor.

## A sampler is made from a description of the console's own, 0x6c bytes

A function at +0x12b96b0 clears 0x6c bytes on its stack, fills them as 27 words from the title's
own sampler state, and a helper at +0x12b9800 calls the device's table entry at +0x1e8 (slot 61)
with (device, those bytes, the descriptor's address), ignoring any result. The PC's
`CreateSampler` takes a `D3D12_SAMPLER_DESC` of 52 bytes; this is not it. The first sampler the
title makes, before its first descriptor copy, has the words
0, 1, 1, 2, 2, 0, 1, 1, 1, 0.0, 12.0, 0, 0, 1, 0, 0, 1 and then zeros.

`gpu` makes the host's sampler of one (`D3D12_SAMPLER_DESC`) taking its words as: flags; the
magnification, minification, mip and z filters; the filter mode; the U, V and W addressing modes;
the minimum and maximum LOD; the LOD bias and a second one; the maximum anisotropy; an anisotropy
bias and threshold; the comparison function; the border colour (four floats); then performance
mip, performance z and four words of min-mip slopes and offsets. The filters and the filter mode
take the image sampler's values (mag and min 0 point, 1 bilinear, 2 aniso-point, 3 aniso-linear;
mip and z 0 none, 1 point, 2 linear; filter mode 0 blend, 1 min, 2 max, which is the host's
reduction type); the addressing modes and the comparison function the host's own. The first
sampler reads so as a trilinear wrapping sampler over LODs 0 to 12 that does not compare (1 is
`NEVER`). Another the title makes after A has aniso-point magnification and minification, point
mips and a maximum anisotropy of 1: at a ratio of 1 an anisotropic filter takes a single sample of
its footprint, so `gpu` takes aniso-point as point and aniso-linear as bilinear there (for a
sampler a program's code holds too, at its ratio field 0, 1 to 1). Nonzero flags, second bias,
anisotropy tuning, performance or min-mip words, a z filter unlike the minification's, and a
comparison, panic: none has been seen.

Source: observed: the title disassembled at +0x12b96b0..+0x12b981e, the bytes logged by
`tempo run`; public: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_sampler_desc,
"RDNA 2" section 8.2.7, table 46 (the image sampler's filter fields and values); the order of
the words after the first sampler's: pending; observed: the second sampler's words, logged by
the panic of a `tempo run` (0, 2, 2, 1, 1, 0, 1, 1, 1, 0.0, 12.0, 0, 0, 1, 0, 0, 1, then zeros).
Used by: `tempo_gpu::descriptor::{CreateConsoleSampler, SAMPLER_DESC}`, `tempo_gpu::sampler::from_console`.

## With an upscaler on, the title gives its samplers a second LOD bias of log2(render / output) - 1

The description's word 12, the second LOD bias, is zero in every sampler the title makes while
its upscaler is off (a run at 3840x2160: no sampler with one). With the upscaler on, samplers
come with a first bias of 0 and a second of -1.788 at a render size of 2224x1248 for an output of
3840x2160, and of -1.783 at 1488x832 for 2560x1440: log2 of the render width over the output
width, less one level. The hardware's sampler has both fields and adds them (`LOD_BIAS` and
`LOD_BIAS_SEC`, the second a signed value of 1.4 bits, -2 to 31/16 of a level); the host's has
one bias, so `gpu` gives it their sum. Left out, the title's textures were read under an upscaler
at the level of the render size, which the upscaled picture shows as blur: in a still scene at
3840x2160 with DLSS, the mean luma gradient of the frames is 6 to 12 % higher with the sum
(8.64 against 8.13 and 8.05 against 7.21, two framings), and the change from one frame to the
next is the same (1.10 against 1.15, 1.12 against 1.13 codes).

Source: observed: the first sampler with a second bias, logged by `tempo run` at the two sizes
(2026-12-17), and none logged with the upscaler off; measured: bursts of four consecutive frames
of the same still scene with and without the sum; public: Mesa's `src/amd/registers` (the
sampler word's `LOD_BIAS` and `LOD_BIAS_SEC` fields); Clancy 87084ed (from VIctory Bogdy, after
pull request #1578 to VODKA), whose code adds them.
Used by: `tempo_gpu::sampler::level_bias`.

## The title copies a sampler's descriptor with CopyDescriptorsSimple

A function at +0x4ecc830, given a descriptor's address and a count, calls the device's table entry
at +0xc0 (slot 24, `CopyDescriptorsSimple` as on the PC) with one descriptor, a destination at the
source plus an offset the title keeps at +0x75e7010, the source, and heap type 1 (`SAMPLER`).

Source: observed: the title disassembled at +0x4ecc830..+0x4ecc884; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-copydescriptorssimple.
Used by: `tempo_gpu::descriptor::CopyDescriptorsSimple`.

## The bytes of a descriptor are ours: a tag and the index of the view they stand for

Every view the title creates goes through the device's table (the device's byte at +0x18 is
nonzero, docs/notes/d3d12-device.md), so the bytes at a descriptor are whatever `gpu` writes there. It
writes a tag (`tmp` and the kind of view) and the index of the view in a table of the views made so
far, kept once per distinct view (resource address and description, view description): bytes 0..3
are `tmp`, byte 3 the kind, 4..8 the index (little-endian), 8..16 the resource's address, for
reading a heap by eye, and the rest of the first 32 bytes, the smallest increment, zero. A
sampler's descriptor is 16 bytes, so only the first 16 are written for it, and 16 are read back
from any. Such bytes
mean the same wherever the title copies them. Bytes without the tag were not written by `gpu`: if
the title builds descriptors itself, decoding them fails, naming the address and the bytes, and the
descriptors must then be the console's own format. A heap's bytes are zeroed when it is made, so a
descriptor nothing was written to is known: its 16 bytes are zero.
Used by: `tempo_gpu::descriptor::{write, read, sampler, CreateDescriptorHeap}`.

## Depth-stencil views: the PC's call, written as our descriptors with kind 7

A function around +0x14a6990 fills a `D3D12_DEPTH_STENCIL_VIEW_DESC` on the stack (at +0x28: the
format, then at +0x2c the dimension it picks from the texture: 3 `TEXTURE2D`, 4
`TEXTURE2DARRAY`, 5 `TEXTURE2DMS` or 6 `TEXTURE2DMSARRAY`, then the mip or slice fields) and calls
the device's table entry at +0xa8 (slot 21, `CreateDepthStencilView` as on the PC) with the
resource, the description and a handle. In our run this came right after the title placed its
4-sample depth-stencil (docs/notes/d3d12-resources.md), and returned to the title.

`gpu` writes a depth-stencil view as its other views: the first 32 bytes of the console's
128-byte descriptor, tag "tmp" and kind 7.

Source: observed: the title disassembled at +0x14a6990..+0x14a6a17, its run past the call under
`tempo run`; public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12device-createdepthstencilview,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_dsv_dimension.
Used by: `tempo_gpu::descriptor::{CreateDepthStencilView, View::DepthStencil}`.

## A table's views are written into the host's shader-visible heap when its work is recorded

A table the title binds is the address of its first descriptor in its heap's memory
(docs/notes/d3d12-command-lists.md), and its descriptors are ours (above): a CBV, SRV or UAV
descriptor is 32 bytes, so slot `n` of the table is at that address plus 32 × `n`, which is also
where a program's descriptor load reads it (8 dwords a slot, docs/notes/translation.md). The host
reads descriptors only from a shader-visible heap set on the list ("At most one heap of each
shader-visible type can be set in the call") and a table is an offset in it.

So each queue's recorder has a region of 65536 views at the end of the host's one shader-visible
CBV/SRV/UAV heap (below), which each run's host list sets. When a draw or dispatch is recorded, each table root argument gets fresh slots in it,
as many as the last slot the pipeline's programs read plus one; the descriptors at the slots they
read are read from the title's memory then, and the host's view of each written at the same slot
from the table's start:

- a raw view of a buffer's bytes in its GPU copy (docs/notes/translation.md);
- a view of the host texture of a 2D texture in a layout shaders read (`GENERIC_READ`, 1, or
  `SHADER_RESOURCE`, 6), with the title's description and the host's format: a texture of the
  title's, or the one a raw view sees (below); one GPU work has not written is filled from the
  title's memory first (docs/notes/gpu-memory.md);
- an unordered access view of the host texture of a 1D, 2D or 3D texture in the layout shaders
  write (`UNORDERED_ACCESS`, 3), with the title's description and the host's format. The texture is
  written by the GPU from then on, and what it holds stays in video memory.

A run is waited for before the next one starts, so each run's tables use the heap from its start
again. A view that does not fit how the program reads it panics, as does a run that would need
more slots than the heap has.

On the first screen the tables hold constant buffer views and a raw view in the frame's ring, and
the intermediate target's shader resource view, which the last draw samples; the dispatch's hold
a 2D texture's view, its 3D texture's unordered access view and two constant buffer views.

The first run of that dispatch reads, at slot 0 of its second table, a view made like
the raw-buffer view above, without a resource object, whose resource description is a texture:
dimension 3 (`TEXTURE2D`), 1 x 1, one mip, format 28 (`R8G8B8A8_UNORM`), one sample, layout 0x100,
flags 0x300000; its view description is format 28, dimension 4 (`D3D12_SRV_DIMENSION_TEXTURE2D`),
mapping 0x1688, one mip, with the texture's address at +40. The title made no resource at that
address, and the four bytes there were 00 00 00 ff. Later runs read a texture of the title's at
that slot. Such a texture gets a host texture of its own the first time, kept in
`SHADER_RESOURCE`, the layout shaders read: the title declares no barriers on a texture it has no
resource for.

Source: public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-setdescriptorheaps,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-setgraphicsrootdescriptortable,
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_barrier_layout; observed:
the tables of a frame of the first screen (`tempo run` with a temporary dump of each submitted
list), and the views and memory the dispatch reads (a local log of a `tempo run`).
Used by: `tempo_gpu::table::Tables`, `tempo_gpu::hosted::raw`,
`tempo_gpu::record::Recorder::{set_draw, dispatch}`.

## The shader-visible view heap shares its upper part with a buffer, and holds views up to its end

The title's one shader-visible view heap has 1,245,184 slots (0x2600000 bytes). Its memory is the
start of a region the title reserves for GPU memory (`XMemVirtualAlloc` of 0xb900000 bytes, then
reservations for physical pages of 0xa00000, 0x100000, 0x1b00000 and more bytes after one another
from the same address); the heap is registered there (above) and made right after. Before it, the
title places a buffer of 182,452,224 bytes at the third reservation (`PlaceResourceAtAddress`,
dimension 1, flags 0x20004), which is 0xb00000 bytes into the heap: from slot 360,448 on, the
heap's memory is that buffer's.

Read at the first mesh pipeline (about 33 s in), the heap holds:

- in slots 0 to 327,678, the title's views and a list of the free slots: a free slot's first
  dword is the next slot's index, the rest zero (264,889 slots);
- from slot 363,796 on, about 111,600 slots of other data (floats, pointers), in some 6,600 runs,
  between which are views (7,560 of them, the last at slot 1,245,126);
- about 70,400 views in all (8,766 shader resource views, 2,444 unordered access views, 8,910
  constant buffer views, 50,303 shader resource views made at an address), of 59,717 distinct
  views. Every slot whose bytes are not zero is one of our descriptors, a free-list link or such
  data: the title builds no descriptor of its own there.

So the views a shader may index reach past the first 1,000,000 slots, and a slot of the heap may
hold bytes that are no descriptor, which only the title knows no shader reads.

Source: observed: the heap's slots read at the first mesh pipeline by a temporary build of `tempo
run` (three runs, the counts above from the last), and the reservations and placement in its log.
Used by: `tempo_shader::translate::REMAP_SLOT`.

## The host holds the title's view heap in one heap with the tables, read again once a run where the CPU wrote it

A host list sets at most one shader-visible view heap (above), and a run's work reads both its
tables and, through the remap (docs/notes/translation.md), the title's view heap. So the host
makes one shader-visible view heap, of 1,000,000 views, the most it takes: slot 0 a null view,
slot 1 the remap, then the host's views of the title's heap, and last a region of 65536 views for
each queue's tables (the title makes two queues; a third panics). A host slot is taken when a
slot of the title's gets a view that programs read from the heap and given back when it loses
it, so the views the title has at once, not its slot numbers, must fit in the 999,998 −
2 × 65536 slots between (more panic). The title's heap has some 70,400 views (above).

The title writes a slot's descriptor on the CPU before it submits the work that reads it (the
console's GPU reads it when the work runs). The host assumes it does not rewrite a slot that work
submitted earlier still reads, as D3D12 asks of descriptors; one that did would change the host's
view under that work too, not yet checked. So the title's heap is read again at most once a run, before the run's first work that reads it: the blocks of its memory the CPU
wrote since are found as for the GPU's copies (docs/notes/gpu-memory.md, a watcher of their own),
each slot in them whose descriptor (its view's index, above) changed gets the host's view anew,
and the remap's changed words are copied up ahead of the run's work. Only a texture's shader
resource view gets one, as a table's would (above): the translations load nothing else from the
heap. Any other view, bytes that are no descriptor (a free-list link, the buffer's data), or a
zero slot leaves the word 0, the null view. A second view heap set while one is held panics.

A slot may keep the view of a texture the title has since let go: the title places a 3840 x 2160
target at 10.4 s, places a 4096 x 4096 `BC4_UNORM` texture at its address at 31.4 s, and at
45.9 s its heap still holds a view of the first, which the title no longer holds a resource of.
D3D12 asks only that work not read such a descriptor, so the slot leaves its word 0, the null
view, until it gets a view of a texture the title holds.

Source: public:
https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nf-d3d12-id3d12graphicscommandlist-setdescriptorheaps;
observed: the heap's census above, the host's largest shader-visible view heap
(docs/notes/translation.md), and the placements and the panic naming the first target's view in
a run (2026-12-08).
Used by: `tempo_gpu::heap`, `tempo_gpu::descriptor::{view_heap, id, view_of}`,
`tempo_gpu::table::Tables::heap_texture`, `tempo_gpu::record::Recorder::read_heap`.

## Nothing reads the host slots of the title's persistent tables through the tables' own places

Most of what the title copies with `CopyDescriptorsSimple` are views that go into tables it keeps from
frame to frame, inside its view heap. A program reads such a table by the address the title binds, and
the layer answers that with slots it stages from the records in the table; a program that picks a view
by its number in the heap picks among the title's pool of single views, which lies elsewhere. The
tables the title fills in a frame and throws away never had host slots made for their own places, as
the title writes them with no call to the device, and nothing misses them.

So a view copied into a persistent table is not made there, and what the slot held is let go. In a
crowd by a pool 313 views a frame had been made for submissions to come to, and 30 are; on a street at
night 530, and 234. The thread that submits spent 0.74 and 1.39 ms a frame on them.

What is left is made on the thread that makes the frame's pass over the heap's buffer views, from the
title's call on: its submission is reached 1 to 2 ms later, and only the views written before the call
matter to it. The submitting thread keeps 0.13 and 0.21 ms, with what the views read asked for.

Source: observed: which slots the translated programs read, and the counts of `TEMPO_PAR_WAITS=1` in
short runs of two scenes (Ryzen 7 9800X3D, RTX 4090, 1080p, 2026-12-28).
Used by: `tempo_gpu::tablefill::persistent_slot`, `tempo_gpu::descriptor` (`copy_simple`),
`tempo_gpu::heapahead`.
